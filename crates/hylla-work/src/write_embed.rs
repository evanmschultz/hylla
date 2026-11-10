//! Durable board work separates saved items from provider availability.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use hylla_config::Cascade;
use hylla_model::{EmbeddingFacet, Node, NodeId};
use hylla_settings::SettingsDb;
use hylla_storage::{EmbeddingWrite, WorkEmbeddingDeclarationId, WorkEmbeddingJobLease};
use serde::{Deserialize, Serialize};

use crate::{BoardEmbedder, WorkGraph, WorkNodeKind};

pub(crate) fn declaration_failure(error: &crate::WorkError) -> bool {
    match error {
        crate::WorkError::Config(_) | crate::WorkError::VectorSearchUnavailable => true,
        crate::WorkError::BoardEmbeddingStatus(source) => matches!(
            source.as_ref(),
            hylla_settings::SettingsError::UnreadableBoardSearch { .. }
                | hylla_settings::SettingsError::UnreadableDeclaration { .. }
        ),
        crate::WorkError::BoardEmbeddingIdentity(source) => matches!(
            source.as_ref(),
            hylla_settings::BoardEmbeddingPublicationError::Config(_)
                | hylla_settings::BoardEmbeddingPublicationError::Declaration(_)
                | hylla_settings::BoardEmbeddingPublicationError::Json(_)
                | hylla_settings::BoardEmbeddingPublicationError::Tokenizer(_)
                | hylla_settings::BoardEmbeddingPublicationError::MissingTokenizer
                | hylla_settings::BoardEmbeddingPublicationError::Disabled
        ),
        _ => false,
    }
}

fn eligible(row: &Node) -> bool {
    crate::decode(row).is_ok_and(|node| match node.kind {
        WorkNodeKind::Card => node.column.is_some(),
        WorkNodeKind::Comment
        | WorkNodeKind::Question
        | WorkNodeKind::Answer
        | WorkNodeKind::Outcome => true,
        _ => false,
    })
}

/// The outcome belongs to a committed node version, never to a later edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardWriteEmbedding {
    pub node_id: NodeId,
    pub version: Option<i64>,
    pub failure: Option<BoardWriteEmbedFailure>,
}

/// Provider availability never changes whether the item was committed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BoardWriteEmbedFailure {
    #[error("the item was saved; meaning search is pending")]
    Pending,
    #[error("the item was saved, but its meaning-search declaration failed: {reason}")]
    Declaration { reason: String },
    #[error("the item was saved, but preparing meaning search timed out after {timeout_ms} ms")]
    Timeout { timeout_ms: u64 },
    #[error("the item was saved, but preparing meaning search failed: {reason}")]
    Failed { reason: String },
    #[error("the item was saved, but it is too long for its meaning-search model")]
    OverCap,
    #[error("the item was saved, but its meaning-search status could not be recorded: {reason}")]
    Status { reason: String },
}

pub(crate) struct WriteEmbeddings {
    pub(crate) settings: SettingsDb,
    pub(crate) cascade: Cascade,
    timeout_ms: u64,
    batch_items: usize,
    retry_interval_ms: u64,
    permits: Arc<tokio::sync::Semaphore>,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<Result<(), String>>>>,
    stopped: AtomicBool,
    pub(crate) failure: Mutex<Option<String>>,
    ownership_failure: Mutex<Option<String>>,
    pub(crate) wake: Arc<tokio::sync::Notify>,
    turn: tokio::sync::Mutex<()>,
    #[cfg(test)]
    discovery_pause: Option<Arc<DiscoveryPause>>,
}

#[cfg(test)]
#[derive(Default)]
struct DiscoveryPause {
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
    fence: Mutex<Option<hylla_storage::WorkEmbeddingJobFence>>,
}

impl Drop for WriteEmbeddings {
    fn drop(&mut self) {
        if let Some(task) = self.task.get_mut().take() {
            task.abort();
        }
    }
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
        let batch: hylla_config::Resolved<std::num::NonZeroUsize> =
            cascade.resolve("board.write_embeddings.batch_items")?;
        let retry: hylla_config::Resolved<std::num::NonZeroU64> =
            cascade.resolve("board.write_embeddings.retry_interval_ms")?;
        Ok(Self {
            settings,
            cascade,
            timeout_ms: timeout.value.get(),
            batch_items: batch.value.get(),
            retry_interval_ms: retry.value.get(),
            permits: Arc::new(tokio::sync::Semaphore::new(concurrency.value.get())),
            task: tokio::sync::Mutex::new(None),
            stopped: AtomicBool::new(false),
            failure: Mutex::new(None),
            ownership_failure: Mutex::new(None),
            wake: Arc::new(tokio::sync::Notify::new()),
            turn: tokio::sync::Mutex::new(()),
            #[cfg(test)]
            discovery_pause: None,
        })
    }

    pub(crate) async fn admission(
        &self,
        rows: &[Node],
    ) -> Result<Option<WorkEmbeddingDeclarationId>, crate::WorkError> {
        if !rows.iter().any(eligible) {
            return Ok(None);
        }
        match self.declaration().await {
            Ok(declaration) => Ok(declaration),
            // Invalid declarations cannot identify a queue job. The saved item remains
            // discoverable by the consumer once the declaration is repaired.
            Err(error) if declaration_failure(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn declaration(
        &self,
    ) -> Result<Option<WorkEmbeddingDeclarationId>, crate::WorkError> {
        let setting = self
            .settings
            .board_search()
            .await
            .map_err(|source| crate::WorkError::BoardEmbeddingStatus(Box::new(source)))?;
        let Some(setting) = setting.filter(|setting| setting.embeddings) else {
            return Ok(None);
        };
        let algo = setting
            .embedding_algo()
            .ok_or(crate::WorkError::VectorSearchUnavailable)?;
        let cascade = self
            .settings
            .current_cascade(&self.cascade)
            .await
            .map_err(|source| crate::WorkError::BoardEmbeddingStatus(Box::new(source)))?;
        let identity = hylla_config::resolve_board_embedding_identity(&cascade, algo)?;
        Ok(Some(
            WorkEmbeddingDeclarationId::parse(identity.declaration_digest())
                .expect("canonical digest"),
        ))
    }

    pub(crate) fn start(self: &Arc<Self>, mut graph: WorkGraph) {
        // The task must not own the runtime that owns its cancellation handle.
        graph.write_embeddings = None;
        let weak = Arc::downgrade(self);
        let delay = Duration::from_millis(self.retry_interval_ms);
        let wake = Arc::clone(&self.wake);
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = tokio::time::sleep(delay) => {},
                    () = wake.notified() => {},
                }
                let Some(runtime) = weak.upgrade() else {
                    return Ok(());
                };
                if runtime.stopped.load(Ordering::Acquire) {
                    return Ok(());
                }
                let result = runtime.consume(&graph).await;
                *runtime.failure.lock().expect("embedding failure lock") =
                    result.as_ref().err().cloned();
                if runtime.stopped.load(Ordering::Acquire) {
                    // Preparation failures leave durable work for the next owner.
                    // Only a failed ownership release makes shutdown incomplete.
                    return match runtime
                        .ownership_failure
                        .lock()
                        .expect("ownership failure lock")
                        .clone()
                    {
                        Some(reason) => Err(reason),
                        None => Ok(()),
                    };
                }
            }
        });
        *self.task.try_lock().expect("embedding task not started") = Some(task);
    }

    async fn stop(&self) -> Result<(), String> {
        self.stopped.store(true, Ordering::Release);
        self.wake.notify_one();
        // Keep the handle until joining completes, so a cancelled caller can wait again.
        let mut task = self.task.lock().await;
        let joined = if let Some(handle) = task.as_mut() {
            let result = handle
                .await
                .map_err(|error| format!("board embedding worker join failed: {error}"));
            task.take();
            result.and_then(|result| result)
        } else {
            Ok(())
        };
        // Explicit drains share the same durable ownership boundary as the managed task.
        let _turn = self.turn.lock().await;
        joined?;
        match self
            .ownership_failure
            .lock()
            .expect("ownership failure lock")
            .clone()
        {
            Some(reason) => Err(reason),
            None => Ok(()),
        }
    }

    async fn consume(&self, graph: &WorkGraph) -> Result<(), String> {
        let _turn = self.turn.lock().await;
        if self.stopped.load(Ordering::Acquire) {
            return Ok(());
        }
        let Some(declaration) = self.declaration().await.map_err(|e| e.to_string())? else {
            return Ok(());
        };
        let setting = self
            .settings
            .board_search()
            .await
            .map_err(|e| e.to_string())?
            .ok_or("board declaration disappeared")?;
        let algo = setting
            .embedding_algo()
            .ok_or("board embeddings disabled")?;
        let captured = self
            .settings
            .board_embedding_identity()
            .await
            .map_err(|e| e.to_string())?;
        if captured.declaration_digest() != declaration.as_str() {
            return Err(
                "board embedding declarations changed; reload the host declarations".into(),
            );
        }
        let current_cascade = self
            .settings
            .current_cascade(&self.cascade)
            .await
            .map_err(|e| e.to_string())?;
        let embedder = BoardEmbedder::resolve(&current_cascade, algo).map_err(|e| e.explain())?;
        let indexed = graph
            .with_vectors(&current_cascade, embedder.dim())
            .await
            .map_err(|e| e.to_string())?;
        let store = indexed
            .file
            .as_ref()
            .ok_or("board embeddings require a file store")?;
        let job = store
            .admit_work_embedding_job(&graph.artifact, &declaration)
            .await
            .map_err(|e| e.to_string())?;
        let now = now_ms()?;
        let lease_ms = i64::try_from(
            self.timeout_ms
                .checked_mul(2)
                .ok_or("embedding lease overflow")?,
        )
        .map_err(|e| e.to_string())?;
        let mut fence = store
            .claim_work_embedding_job(
                &job.uuid,
                &uuid::Uuid::new_v4().to_string(),
                WorkEmbeddingJobLease {
                    now_ms: now,
                    lease_until_ms: now
                        .checked_add(lease_ms)
                        .ok_or("embedding lease overflow")?,
                },
            )
            .await
            .map_err(|e| e.to_string())?;
        let result = async {
            let limit = std::num::NonZeroU32::new(
                u32::try_from(self.batch_items)
                    .map_err(|_| "board embedding batch_items exceeds page capacity")?,
            )
            .ok_or("empty embedding batch")?;
            let mut after = None;
            loop {
                if self.stopped.load(Ordering::Acquire) {
                    return Ok(());
                }
                renew(store, &mut fence, lease_ms).await?;
                let page = store
                    .accepted_work_embedding_attempts_page(&fence, now_ms()?, limit, after)
                    .await
                    .map_err(|e| e.to_string())?;
                for attempt in page.items {
                    if self.stopped.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    renew(store, &mut fence, lease_ms).await?;
                    let publication = store
                        .board_embedding_publication(
                            fence.clone(),
                            attempt,
                            graph.artifact.clone(),
                            declaration.clone(),
                            now_ms()?,
                        )
                        .map_err(|e| e.to_string())?;
                    let published = self
                        .settings
                        .publish_board_embedding_attempt(captured.clone(), publication)
                        .await
                        .map_err(|e| e.to_string())?;
                    for cleanup in published.cleanup {
                        cleanup.map_err(|e| e.to_string())?;
                    }
                }
                after = page.next_cursor;
                if after.is_none() {
                    break;
                }
            }
            let query = hylla_model::NodeQuery {
                scope: Some(hylla_model::Scope::Artifact(graph.artifact.clone())),
                kinds: [
                    WorkNodeKind::Card,
                    WorkNodeKind::Comment,
                    WorkNodeKind::Question,
                    WorkNodeKind::Answer,
                    WorkNodeKind::Outcome,
                ]
                .into_iter()
                .map(|kind| kind.as_str().into())
                .collect(),
                ..Default::default()
            };
            let mut after = None;
            loop {
                if self.stopped.load(Ordering::Acquire) {
                    break;
                }
                renew(store, &mut fence, lease_ms).await?;
                #[cfg(test)]
                let discovery_fence = fence.clone();
                let page = with_live_lease(store, &mut fence, lease_ms, async {
                    #[cfg(test)]
                    if let Some(pause) = &self.discovery_pause {
                        let first = {
                            let mut observed = pause.fence.lock().expect("pause fence");
                            if observed.is_none() {
                                *observed = Some(discovery_fence);
                                true
                            } else {
                                false
                            }
                        };
                        if first {
                            pause.entered.notify_one();
                            pause.release.notified().await;
                        }
                    }
                    store.nodes_page(query.clone(), limit, after).await
                })
                .await?
                .map_err(|e| e.to_string())?;
                after = page.next_cursor;
                let mut rows = Vec::with_capacity(page.items.len());
                for row in page.items {
                    if self.stopped.load(Ordering::Acquire) {
                        break;
                    }
                    if !eligible(&row) {
                        continue;
                    }
                    renew(store, &mut fence, lease_ms).await?;
                    let key = hylla_storage::WorkEmbeddingCoverageKey {
                        node_id: row.core.id.clone(),
                        facet: EmbeddingFacet::Content,
                        version_start: row.version.version_start,
                        content_fingerprint: row.core.content_fingerprint(),
                    };
                    let receipt = store
                        .work_embedding_coverage(&fence, &key, now_ms()?)
                        .await
                        .map_err(|e| e.to_string())?;
                    if receipt {
                        let node = crate::decode(&row).map_err(|e| e.to_string())?;
                        let saved = self.outcome(&node).await.map_err(|e| e.to_string())?;
                        if saved.as_ref().is_some_and(|report| {
                            matches!(
                                report.failure,
                                Some(BoardWriteEmbedFailure::Declaration { .. })
                            )
                        }) {
                            self.record(
                                std::slice::from_ref(&row),
                                row.core
                                    .embedding_rejected
                                    .then_some(BoardWriteEmbedFailure::OverCap),
                            )
                            .await?;
                        }
                    } else {
                        rows.push(row);
                    }
                }
                if self.stopped.load(Ordering::Acquire) {
                    break;
                }
                if rows.is_empty() {
                    if after.is_none() {
                        break;
                    }
                    continue;
                }
                renew(store, &mut fence, lease_ms).await?;
                let texts: Vec<_> = rows
                    .iter()
                    .map(|row| {
                        let node = crate::decode(row).expect("eligible row");
                        match node.title {
                            Some(title) => format!("{title}\n\n{}", node.body),
                            None => node.body,
                        }
                    })
                    .collect();
                let refs: Vec<_> = texts.iter().map(String::as_str).collect();
                let _permit = with_live_lease(store, &mut fence, lease_ms, self.permits.acquire())
                    .await?
                    .map_err(|e| e.to_string())?;
                let outcomes = match with_live_lease(
                    store,
                    &mut fence,
                    lease_ms,
                    tokio::time::timeout(
                        Duration::from_millis(self.timeout_ms),
                        embedder.embed(&refs),
                    ),
                )
                .await?
                {
                    Ok(Ok(outcomes)) => outcomes,
                    Ok(Err(error)) => {
                        self.record(
                            &rows,
                            Some(BoardWriteEmbedFailure::Failed {
                                reason: error.to_string(),
                            }),
                        )
                        .await?;
                        return Err(error.to_string());
                    }
                    Err(_) => {
                        self.record(
                            &rows,
                            Some(BoardWriteEmbedFailure::Timeout {
                                timeout_ms: self.timeout_ms,
                            }),
                        )
                        .await?;
                        return Err("board provider timed out".into());
                    }
                };
                if outcomes.len() != rows.len() {
                    return Err("model returned a different number of outcomes than items".into());
                }
                let refused: Vec<_> = outcomes
                    .iter()
                    .map(|outcome| matches!(outcome, hylla_llm::EmbedOutcome::TooLong { .. }))
                    .collect();
                let writes = rows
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
                renew(store, &mut fence, lease_ms).await?;
                let attempt = uuid::Uuid::new_v4().to_string();
                store
                    .checkpoint_work_embedding_result(
                        &fence,
                        hylla_storage::WorkEmbeddingAcceptedBatch {
                            job_uuid: job.uuid.clone(),
                            attempt_uuid: attempt.clone(),
                            writes,
                        },
                        now_ms()?,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                let publication = store
                    .board_embedding_publication(
                        fence.clone(),
                        attempt,
                        graph.artifact.clone(),
                        declaration.clone(),
                        now_ms()?,
                    )
                    .map_err(|e| e.to_string())?;
                let published = self
                    .settings
                    .publish_board_embedding_attempt(captured.clone(), publication)
                    .await
                    .map_err(|e| e.to_string())?;
                for cleanup in published.cleanup {
                    cleanup.map_err(|e| e.to_string())?;
                }
                if published.value.state != hylla_storage::WorkEmbeddingResultState::Published {
                    return Err("board changed while embedding; durable work will retry".into());
                }
                for (row, refused) in rows.iter().zip(refused) {
                    with_live_lease(
                        store,
                        &mut fence,
                        lease_ms,
                        self.record(
                            std::slice::from_ref(row),
                            refused.then_some(BoardWriteEmbedFailure::OverCap),
                        ),
                    )
                    .await??;
                }
                if after.is_none() {
                    break;
                }
            }
            Ok(())
        }
        .await;
        let released = store
            .release_work_embedding_job(&fence, now_ms()?)
            .await
            .map_err(|e| e.to_string());
        *self
            .ownership_failure
            .lock()
            .expect("ownership failure lock") = released.as_ref().err().cloned();
        match (result, released) {
            (Ok(()), released) => released,
            (Err(error), Ok(())) => Err(error),
            (Err(error), Err(release)) => Err(format!(
                "{error}; durable ownership release failed: {release}"
            )),
        }
    }

    pub(crate) async fn outcome(
        &self,
        node: &crate::WorkNode,
    ) -> Result<Option<BoardWriteEmbedding>, crate::WorkError> {
        self.settings
            .setting_get(&format!("board.write_embedding.{}", node.uuid))
            .await
            .map_err(|source| crate::WorkError::BoardEmbeddingStatus(Box::new(source)))?
            .map(|entry| {
                serde_json::from_value(entry.value).map_err(|error| crate::WorkError::Corrupt {
                    id: node.id.clone(),
                    reason: format!("unreadable embedding outcome: {error}"),
                })
            })
            .transpose()
    }

    pub(crate) async fn settle(
        &self,
        node: &crate::WorkNode,
        saved: Option<&BoardWriteEmbedding>,
        report: Option<&BoardWriteEmbedding>,
    ) -> Result<(), crate::WorkError> {
        if saved == report {
            return Ok(());
        }
        let key = format!("board.write_embedding.{}", node.uuid);
        let mut values = vec![(
            "board.write_embedding_revision".to_owned(),
            serde_json::json!(uuid::Uuid::new_v4().to_string()),
        )];
        let result = if let Some(report) = report {
            values.push((
                key,
                serde_json::to_value(report).expect("status serializes"),
            ));
            self.settings.setting_set_all(&values).await
        } else {
            self.settings
                .setting_delete_and_set_all(&key, &values)
                .await
        };
        result.map_err(|source| crate::WorkError::BoardEmbeddingStatus(Box::new(source)))
    }

    async fn record(
        &self,
        rows: &[Node],
        failure: Option<BoardWriteEmbedFailure>,
    ) -> Result<(), String> {
        for row in rows {
            let node = crate::decode(row).map_err(|e| e.to_string())?;
            let saved = self.outcome(&node).await.map_err(|e| e.to_string())?;
            let report = BoardWriteEmbedding {
                node_id: row.core.id.clone(),
                version: Some(row.version.version_start.value()),
                failure: failure.clone(),
            };
            self.settle(&node, saved.as_ref(), Some(&report))
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

async fn renew(
    store: &hylla_storage_sqlite::SqliteStorage,
    fence: &mut hylla_storage::WorkEmbeddingJobFence,
    lease_ms: i64,
) -> Result<(), String> {
    let now = now_ms()?;
    if fence.lease_until_ms.saturating_sub(now) > lease_ms / 2 {
        return Ok(());
    }
    let lease_until_ms = now
        .checked_add(lease_ms)
        .ok_or("embedding lease overflow")?
        .max(
            fence
                .lease_until_ms
                .checked_add(1)
                .ok_or("embedding lease overflow")?,
        );
    *fence = store
        .renew_work_embedding_job(
            fence,
            WorkEmbeddingJobLease {
                now_ms: now,
                lease_until_ms,
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

// Keeping the operation pinned avoids restarting a read or paid request at each renewal.
// This is scoped to one operation and spawns no task that could outlive its owner.
async fn with_live_lease<T>(
    store: &hylla_storage_sqlite::SqliteStorage,
    fence: &mut hylla_storage::WorkEmbeddingJobFence,
    lease_ms: i64,
    operation: impl std::future::Future<Output = T>,
) -> Result<T, String> {
    tokio::pin!(operation);
    let tick_ms = u64::try_from((lease_ms / 4).max(1)).map_err(|e| e.to_string())?;
    loop {
        tokio::select! {
            result = &mut operation => return Ok(result),
            () = tokio::time::sleep(Duration::from_millis(tick_ms)) => renew(store, fence, lease_ms).await?,
        }
    }
}

fn now_ms() -> Result<i64, String> {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    i64::try_from(elapsed.as_millis()).map_err(|e| e.to_string())
}

impl WorkGraph {
    /// Stops the shared consumer after its current batch reaches durable publication and ownership release.
    /// Remaining intent and accepted results stay available to a newly attached consumer.
    ///
    /// # Errors
    /// A worker, join or durable ownership release failure. All clones share this stop state.
    pub async fn stop_board_write_embeddings(&self) -> Result<(), BoardWriteEmbedFailure> {
        let Some(runtime) = &self.write_embeddings else {
            return Ok(());
        };
        runtime
            .stop()
            .await
            .map_err(|reason| BoardWriteEmbedFailure::Failed { reason })
    }

    /// Drains one durable board embedding turn through the same worker used by attached hosts.
    ///
    /// # Errors
    /// A declaration, provider, ownership or anchored publication failure; saved items are unchanged.
    pub async fn prepare_board_embeddings(&self) -> Result<(), BoardWriteEmbedFailure> {
        let Some(runtime) = &self.write_embeddings else {
            return Ok(());
        };
        let result = runtime.consume(self).await;
        *runtime.failure.lock().expect("embedding failure lock") = result.as_ref().err().cloned();
        result.map_err(|reason| BoardWriteEmbedFailure::Failed { reason })
    }

    pub(crate) async fn current_board_embedding_nodes(
        &self,
    ) -> Result<std::collections::HashSet<NodeId>, crate::WorkError> {
        self.current_board_embedding_nodes_filtered(None).await
    }

    pub(crate) async fn current_board_embedding_node(
        &self,
        node: &NodeId,
    ) -> Result<bool, crate::WorkError> {
        Ok(self
            .current_board_embedding_nodes_filtered(Some(node))
            .await?
            .contains(node))
    }

    async fn current_board_embedding_nodes_filtered(
        &self,
        node: Option<&NodeId>,
    ) -> Result<std::collections::HashSet<NodeId>, crate::WorkError> {
        let Some(runtime) = &self.write_embeddings else {
            return Ok(Default::default());
        };
        let Some(declaration) = runtime.declaration().await? else {
            return Ok(Default::default());
        };
        let authoritative =
            runtime
                .settings
                .board_embedding_identity()
                .await
                .map_err(|source| match source {
                    source @ (hylla_settings::BoardEmbeddingPublicationError::Connection(_)
                    | hylla_settings::BoardEmbeddingPublicationError::Storage(_)) => {
                        crate::WorkError::Storage(hylla_storage::StorageError::Backend(Box::new(
                            source,
                        )))
                    }
                    source => crate::WorkError::BoardEmbeddingIdentity(Box::new(source)),
                })?;
        if authoritative.declaration_digest() != declaration.as_str() {
            return Ok(Default::default());
        }
        let Some(store) = &self.file else {
            return Ok(Default::default());
        };
        if let Some(node) = node {
            let covered = store
                .current_work_embedding_node(&self.artifact, &declaration, node)
                .await
                .map_err(|error| crate::WorkError::Storage(error.into()))?;
            return Ok(if covered {
                std::collections::HashSet::from([node.clone()])
            } else {
                Default::default()
            });
        }
        store
            .current_work_embedding_nodes(&self.artifact, &declaration)
            .await
            .map_err(|error| crate::WorkError::Storage(error.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_config::Layer;

    #[tokio::test]
    async fn successful_results_clear_pending_once_and_repair_moves_warning_revision() {
        let mut cascade = Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).unwrap();
        cascade.push(Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML).unwrap());
        cascade.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let settings = SettingsDb::open_in_memory().await.unwrap();
        let runtime = WriteEmbeddings::new(settings.clone(), cascade.clone()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).unwrap();
        let graph = WorkGraph::open_at(&path, &cascade).await.unwrap();
        let card = graph
            .create_card(
                crate::NewCard {
                    key: "status-cost".into(),
                    author: crate::Author::new("worker").unwrap(),
                    title: "Status cost".into(),
                    column: "backlog".into(),
                    body: "Saved".into(),
                    to: vec![],
                },
                &crate::DeclaredColumns::new(["backlog"]).unwrap(),
            )
            .await
            .unwrap();
        let success = BoardWriteEmbedding {
            node_id: card.id.clone(),
            version: Some(1),
            failure: None,
        };
        runtime.settle(&card, None, Some(&success)).await.unwrap();
        assert_eq!(runtime.outcome(&card).await.unwrap(), Some(success.clone()));
        let completed_revision = settings
            .setting_get("board.write_embedding_revision")
            .await
            .unwrap()
            .expect("completion clears a displayed pending warning")
            .value;
        runtime
            .settle(&card, Some(&success), Some(&success))
            .await
            .unwrap();
        assert_eq!(
            settings
                .setting_get("board.write_embedding_revision")
                .await
                .unwrap()
                .unwrap()
                .value,
            completed_revision
        );
        let failure = BoardWriteEmbedding {
            failure: Some(BoardWriteEmbedFailure::Failed {
                reason: "provider refused".into(),
            }),
            ..success.clone()
        };
        runtime
            .settle(&card, Some(&success), Some(&failure))
            .await
            .unwrap();
        let failed_revision = settings
            .setting_get("board.write_embedding_revision")
            .await
            .unwrap()
            .expect("failure invalidates warnings")
            .value;
        runtime
            .settle(&card, Some(&failure), Some(&success))
            .await
            .unwrap();
        let repaired_revision = settings
            .setting_get("board.write_embedding_revision")
            .await
            .unwrap()
            .expect("repair invalidates warnings")
            .value;
        assert_ne!(failed_revision, repaired_revision);
        runtime
            .settle(&card, Some(&success), Some(&success))
            .await
            .unwrap();
        assert_eq!(
            settings
                .setting_get("board.write_embedding_revision")
                .await
                .unwrap()
                .unwrap()
                .value,
            repaired_revision
        );
    }

    #[tokio::test]
    async fn consumer_discovery_crosses_original_lease_then_publishes_each_page_once() {
        let dir = tempfile::tempdir().expect("fixture");
        let provider = hylla_test_support::fixture_server::spawn_bag_of_words_embeddings_server(
            16,
            None,
            "provider-refuses",
        );
        let mut cascade = Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).expect("definitions");
        cascade.push(Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML).unwrap());
        cascade.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        cascade.push(
            Layer::defaults("[board.write_embeddings]\ntimeout_ms = 100\nbatch_items = 1\n")
                .unwrap(),
        );
        let settings = SettingsDb::open_in_memory().await.unwrap();
        settings
            .setting_set(
                "models.board",
                &serde_json::json!({
                    "model": "fx/bag-of-words", "embedding_dim": 16,
                    "max_input_tokens": 8192, "tokenizer": "cl100k_base", "max_batch_tokens": 100000
                }),
            )
            .await
            .unwrap();
        settings
            .setting_set(
                "providers.fx",
                &serde_json::json!({
                    "base_url": format!("{}/v1", provider.base_url), "auth_mode": "none",
                    "timeout_ms": 5000, "connect_timeout_ms": 5000
                }),
            )
            .await
            .unwrap();
        settings
            .board_search_set(&hylla_settings::BoardSearchSettings {
                embeddings: true,
                embedding_model: Some("board".into()),
                similarity_threshold: Some(-1.0),
                keyword_weight: 1.0,
                vector_weight: 1.0,
                search_deadline_ms: Some(5000),
            })
            .await
            .unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).unwrap();
        let graph = WorkGraph::open_at(&path, &cascade).await.unwrap();
        let mut cards = Vec::new();
        for key in ["alpha", "beta", "gamma"] {
            cards.push(
                graph
                    .create_card(
                        crate::NewCard {
                            key: key.into(),
                            author: crate::Author::new("worker").unwrap(),
                            title: key.into(),
                            column: "backlog".into(),
                            body: "lease progress".into(),
                            to: vec![],
                        },
                        &crate::DeclaredColumns::new(["backlog"]).unwrap(),
                    )
                    .await
                    .unwrap(),
            );
        }
        let control = crate::open_sqlite_at(&path, &cascade).await.unwrap();
        control
            .configure_embedding_dim(std::num::NonZeroU32::new(16).unwrap())
            .unwrap();
        control.ensure_work_receipt_schema().await.unwrap();
        let mut runtime = WriteEmbeddings::new(settings.clone(), cascade.clone()).unwrap();
        let declaration = runtime.declaration().await.unwrap().unwrap();
        let indexed = graph
            .with_vectors(&cascade, std::num::NonZeroU32::new(16).unwrap())
            .await
            .unwrap();
        let job = control
            .admit_work_embedding_job(&graph.artifact, &declaration)
            .await
            .unwrap();
        let now = now_ms().unwrap();
        let seed = control
            .claim_work_embedding_job(
                &job.uuid,
                "11111111-1111-4111-8111-111111111111",
                WorkEmbeddingJobLease {
                    now_ms: now,
                    lease_until_ms: now + 5000,
                },
            )
            .await
            .unwrap();
        let row = indexed
            .storage
            .get_node(
                &hylla_model::Scope::Artifact(graph.artifact.clone()),
                &cards[0].id,
            )
            .await
            .unwrap();
        let attempt = "33333333-3333-4333-8333-333333333333";
        let accepted = control
            .checkpoint_work_embedding_result(
                &seed,
                hylla_storage::WorkEmbeddingAcceptedBatch {
                    job_uuid: job.uuid,
                    attempt_uuid: attempt.into(),
                    writes: vec![EmbeddingWrite {
                        node_id: row.core.id.clone(),
                        facet: EmbeddingFacet::Content,
                        expected_version_start: row.version.version_start,
                        expected_content_fingerprint: row.core.content_fingerprint(),
                        outcome: hylla_storage::EmbeddingOutcome::Embedded(vec![0.25; 16]),
                    }],
                },
                now,
            )
            .await
            .unwrap();
        control
            .release_work_embedding_job(&seed, now)
            .await
            .unwrap();
        let pause = Arc::new(DiscoveryPause::default());
        runtime.discovery_pause = Some(pause.clone());
        let runtime = Arc::new(runtime);
        let consuming = tokio::spawn({
            let runtime = runtime.clone();
            let graph = graph.clone();
            async move { runtime.consume(&graph).await }
        });
        tokio::time::timeout(Duration::from_secs(5), pause.entered.notified())
            .await
            .expect("discovery entered");
        let original = pause.fence.lock().unwrap().clone().expect("original fence");
        let control = crate::open_sqlite_at(&path, &cascade).await.unwrap();
        control.ensure_work_receipt_schema().await.unwrap();
        // The deadline comes from the captured production fence, not an estimated scheduling delay.
        let remaining = original
            .lease_until_ms
            .saturating_sub(now_ms().unwrap())
            .max(0) as u64;
        tokio::time::sleep(Duration::from_millis(remaining + 1)).await;
        let now = now_ms().unwrap();
        let takeover = control
            .claim_work_embedding_job(
                &original.job_uuid,
                "22222222-2222-4222-8222-222222222222",
                WorkEmbeddingJobLease {
                    now_ms: now,
                    lease_until_ms: now + 200,
                },
            )
            .await;
        pause.release.notify_one();
        let result = tokio::time::timeout(Duration::from_secs(5), consuming)
            .await
            .expect("bounded drain")
            .unwrap();
        assert!(
            takeover.is_err(),
            "discovery must renew before the original deadline"
        );
        result.expect("consumer must make progress after discovery");
        let declaration = runtime.declaration().await.unwrap().unwrap();
        let covered = control
            .current_work_embedding_nodes(&graph.artifact, &declaration)
            .await
            .unwrap();
        for card in &cards {
            assert!(covered.contains(&card.id), "every page publishes");
        }
        let calls = provider.calls.load(Ordering::SeqCst);
        runtime.consume(&graph).await.expect("covered replay");
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            calls,
            "covered content must not be paid twice"
        );
        assert_eq!(
            calls, 2,
            "accepted content replays without another paid submission"
        );
        let now = now_ms().unwrap();
        let released = control
            .claim_work_embedding_job(
                &original.job_uuid,
                "22222222-2222-4222-8222-222222222222",
                WorkEmbeddingJobLease {
                    now_ms: now,
                    lease_until_ms: now + 200,
                },
            )
            .await
            .expect("turn releases ownership");
        let replayed = control
            .work_embedding_result(&released, attempt, now)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            replayed.uuid, accepted.uuid,
            "replay retains the accepted result identity"
        );
        assert_eq!(
            replayed.state,
            hylla_storage::WorkEmbeddingResultState::Published
        );
        control
            .release_work_embedding_job(&released, now)
            .await
            .unwrap();
    }
}
