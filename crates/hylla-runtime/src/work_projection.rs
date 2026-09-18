//! Run events → the work graph: one run node, one card per step, a card's column moved as its
//! events arrive.
//!
//! The board is a PROJECTION of the work graph and the event log stays the causal record, so this
//! module writes only what the log already says. The column an event moves a card to is read from
//! the DECLARED vocabulary in `settings.db` at the moment the event is projected; nothing here
//! names a column or an event.
//!
//! Every column change is ONE versioned write: the card re-opens at a fresh snapshot and the store
//! closes the prior window in the same transaction, so "which column, when" stays queryable.

use std::collections::HashMap;

use futures::TryStreamExt;
use hylla_model::{
    ArtifactRef, ChangeSet, ModelError, NodeId, NodeQuery, Scope, Snapshot, SnapshotPredicate,
    SnapshotWindow,
};
use hylla_settings::{SettingsDb, SettingsError};
use hylla_storage::{Storage, StorageError};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind};
use hylla_workflow::{Event, EventEmitter, EventError, EventId, EventScope};
use tokio::sync::{broadcast, oneshot};
use uuid::Uuid;

/// The scope `hylla-work` writes every work node under. Restated because the crate keeps it
/// private and exposes no revise API; a mismatch surfaces as a missing node on the first move.
const WORK_ARTIFACT_ID: &str = "hylla.work";
const WORK_BRANCH: &str = "main";

/// Row content in the shape `hylla-work` reads back; a revision must stay readable through
/// [`WorkGraph::node`], which every move verifies.
fn payload(author: &Author, column: &str) -> String {
    serde_json::json!({
        "uuid": Uuid::new_v4(),
        "author": author.as_str(),
        "body": column,
    })
    .to_string()
}

/// The column a stored card row carries.
fn column_of(node: &hylla_model::Node) -> Result<String, ProjectionError> {
    let corrupt = |reason: &str| ProjectionError::Corrupt {
        id: node.core.id.clone(),
        reason: reason.to_owned(),
    };
    let content = node
        .core
        .content
        .as_deref()
        .ok_or_else(|| corrupt("no content"))?;
    let value: serde_json::Value =
        serde_json::from_str(content).map_err(|e| corrupt(&e.to_string()))?;
    value
        .get("body")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| corrupt("no string body"))
}

/// Failures projecting a run into the work graph. Every refusal names what it refused.
#[derive(Debug, thiserror::Error)]
pub enum ProjectionError {
    /// An event's name has no declaration in `settings.db` at projection time.
    #[error("event {event:?} is not declared in the workflow event vocabulary")]
    UndeclaredEvent {
        /// The event name.
        event: String,
    },
    /// A step-lifecycle event whose declaration names no board column: the card cannot be
    /// placed, and dropping the event would leave the board silently wrong.
    #[error("step event {event:?} declares no board column")]
    NoDeclaredColumn {
        /// The event name.
        event: String,
    },
    /// An event's declared column is not in the declared column vocabulary.
    #[error("event {event:?} names undeclared board column {column:?}")]
    UndeclaredColumn {
        /// The event name.
        event: String,
        /// The column it names.
        column: String,
    },
    /// The projection was built for a different run than the one being driven; it would project
    /// nothing and report success.
    #[error("projection is for run {projection:?} but run {driven:?} was driven")]
    ForeignRun {
        /// The run the projection follows.
        projection: String,
        /// The run actually driven.
        driven: String,
    },
    /// A work row this projection wrote does not read back as a column revision.
    #[error("work row {id} is not a column revision: {reason}")]
    Corrupt {
        /// Offending row.
        id: NodeId,
        /// What was wrong.
        reason: String,
    },
    /// Work-graph failure.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// Reading the declared vocabulary failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// Replaying the durable event log failed.
    #[error(transparent)]
    Event(#[from] EventError),
    /// Snapshot arithmetic failure.
    #[error(transparent)]
    Model(#[from] ModelError),
    /// Storage failure.
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// One window of a card's column history.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnWindow {
    /// The column the card sat in.
    pub column: String,
    /// When it sat there; `version_end == None` is the current column.
    pub window: SnapshotWindow,
}

/// A card's full column history, oldest first.
///
/// # Errors
/// Storage failure, or a row that is not a column revision.
pub async fn column_history<S: Storage>(
    work: &WorkGraph<S>,
    card: &NodeId,
) -> Result<Vec<ColumnWindow>, ProjectionError> {
    let rows: Vec<hylla_model::Node> = work
        .storage()
        .nodes(NodeQuery {
            scope: Some(work_scope()?),
            kinds: vec![WorkNodeKind::Card.as_str().into()],
            snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::committed(0)?)),
            ..NodeQuery::default()
        })
        .try_filter(|node| std::future::ready(&node.core.id == card))
        .try_collect()
        .await?;
    let mut history = rows
        .into_iter()
        .map(|node| {
            Ok(ColumnWindow {
                column: column_of(&node)?,
                window: node.version,
            })
        })
        .collect::<Result<Vec<_>, ProjectionError>>()?;
    history.sort_by_key(|w| w.window.version_start);
    Ok(history)
}

fn work_scope() -> Result<Scope, ModelError> {
    Ok(Scope::Artifact(ArtifactRef::new(
        WORK_ARTIFACT_ID,
        WORK_BRANCH,
    )?))
}

/// Keys become id segments, where `/` would forge another path; escaping keeps distinct run and
/// step names distinct.
fn escape(raw: &str) -> String {
    raw.replace('%', "%25")
        .replace('/', "%2F")
        .replace(':', "%3A")
}

/// Projects ONE run's events into the work graph.
pub struct WorkProjection<S: Storage> {
    work: WorkGraph<S>,
    settings: SettingsDb,
    author: Author,
    run_id: String,
    run_node: Option<NodeId>,
    /// step key → (card id, current column).
    cards: HashMap<String, (NodeId, String)>,
    /// Last event applied; the durable log is replayed after it, so ids at or before it are
    /// already projected.
    last: Option<EventId>,
}

impl<S: Storage> WorkProjection<S> {
    /// A projection of `run_id` into `work`, reading the vocabulary from `settings` and writing
    /// every row as `author`.
    pub fn new(
        work: WorkGraph<S>,
        settings: SettingsDb,
        author: Author,
        run_id: impl Into<String>,
    ) -> Self {
        Self {
            work,
            settings,
            author,
            run_id: run_id.into(),
            run_node: None,
            cards: HashMap::new(),
            last: None,
        }
    }

    /// The work graph written into.
    pub fn work(&self) -> &WorkGraph<S> {
        &self.work
    }

    /// The run this projection follows.
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Follows `rx` until `done` fires, then drains the durable log for this run.
    ///
    /// A lagged receiver re-reads the durable log from the last applied event rather than skip
    /// what the channel overwrote; the log is written before broadcast, so it holds every event
    /// the channel lost. Returns the number of events the channel reported lost, all recovered.
    ///
    /// # Errors
    /// The first projection or replay failure; nothing after it is applied.
    pub async fn follow(
        &mut self,
        emitter: &EventEmitter,
        mut rx: broadcast::Receiver<Event>,
        mut done: oneshot::Receiver<()>,
    ) -> Result<u64, ProjectionError> {
        let mut lagged = 0u64;
        loop {
            tokio::select! {
                // Live events first, so a finished run still projects in arrival order.
                biased;
                received = rx.recv() => match received {
                    Ok(event) => self.apply(&event).await?,
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        lagged += missed;
                        self.catch_up(emitter).await?;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                // A dropped sender means the run is over too; either way the log is final.
                _ = &mut done => break,
            }
        }
        self.catch_up(emitter).await?;
        Ok(lagged)
    }

    async fn catch_up(&mut self, emitter: &EventEmitter) -> Result<(), ProjectionError> {
        let after = self.last.as_ref().map(|id| id.as_str().to_owned());
        let listing = emitter
            .events_after(after.as_deref(), Some(&self.run_id), None)
            .await?;
        for event in &listing.items {
            self.apply(event).await?;
        }
        Ok(())
    }

    /// Projects one event. Events of other runs and events already applied are ignored.
    ///
    /// # Errors
    /// An undeclared event or column, a step-lifecycle event with no declared column, or a
    /// work-graph write failure.
    pub async fn apply(&mut self, event: &Event) -> Result<(), ProjectionError> {
        if event.run_id.as_deref() != Some(self.run_id.as_str()) {
            return Ok(());
        }
        if self.last.as_ref().is_some_and(|last| event.id <= *last) {
            return Ok(());
        }
        let run = self.ensure_run(event).await?;
        if let Some(step_key) = event.step_key.as_deref()
            && let Some(column) = self.declared_column(event).await?
        {
            self.move_card(&run, step_key, column).await?;
        }
        self.last = Some(event.id.clone());
        Ok(())
    }

    async fn ensure_run(&mut self, event: &Event) -> Result<NodeId, ProjectionError> {
        if let Some(run) = &self.run_node {
            return Ok(run.clone());
        }
        let node = self
            .work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Run,
                    key: escape(&self.run_id),
                    author: self.author.clone(),
                    body: event.workflow.clone().unwrap_or_default(),
                },
                &[],
            )
            .await?;
        self.run_node = Some(node.id.clone());
        Ok(node.id)
    }

    /// The column the DECLARATION moves a step to, `None` for an event that moves no step.
    async fn declared_column(&self, event: &Event) -> Result<Option<String>, ProjectionError> {
        let name = event.name.wire();
        let decl = self.settings.vocab_event_get(name).await?.ok_or_else(|| {
            ProjectionError::UndeclaredEvent {
                event: name.to_owned(),
            }
        })?;
        let Some(column) = decl.board_column else {
            // A step-scoped event exists to move a step; other scopes may annotate one.
            return if decl.scope == EventScope::Step.wire() {
                Err(ProjectionError::NoDeclaredColumn {
                    event: name.to_owned(),
                })
            } else {
                Ok(None)
            };
        };
        let columns = self.settings.vocab_column_list(None).await?;
        if !columns.items.iter().any(|c| c.name == column) {
            return Err(ProjectionError::UndeclaredColumn {
                event: name.to_owned(),
                column,
            });
        }
        Ok(Some(column))
    }

    async fn move_card(
        &mut self,
        run: &NodeId,
        step_key: &str,
        column: String,
    ) -> Result<(), ProjectionError> {
        let Some((card, current)) = self.cards.get(step_key).cloned() else {
            let node = self
                .work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Card,
                        key: format!("{}:{}", escape(&self.run_id), escape(step_key)),
                        author: self.author.clone(),
                        body: column.clone(),
                    },
                    &[(WorkEdgeKind::StepOf, run.clone())],
                )
                .await?;
            self.cards.insert(step_key.to_owned(), (node.id, column));
            return Ok(());
        };
        if current == column {
            return Ok(());
        }
        self.revise(&card, &column).await?;
        self.cards.insert(step_key.to_owned(), (card, column));
        Ok(())
    }

    /// Re-opens `card` at the next committed band carrying `column`; the store closes the prior
    /// window at that band in the same write.
    async fn revise(&self, card: &NodeId, column: &str) -> Result<(), ProjectionError> {
        let scope = work_scope()?;
        let storage = self.work.storage();
        let mut node = storage.get_node(&scope, card).await?;
        let head = storage.graph_head(Some(scope.clone())).await?;
        let band = head.max_snapshot / Snapshot::SCALE + 1;
        node.version = SnapshotWindow::open(Snapshot::committed(band)?);
        node.core.content = Some(payload(&self.author, column));
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![node],
                edges: Vec::new(),
            })
            .await?;
        let read = self.work.node(card).await?;
        if read.body != column {
            return Err(ProjectionError::Corrupt {
                id: card.clone(),
                reason: format!("HEAD reads column {:?}, wrote {column:?}", read.body),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::escape;

    #[test]
    fn escaping_keeps_distinct_keys_distinct() {
        assert_ne!(escape("a/b"), escape("a%2Fb"));
        assert_ne!(
            format!("{}:{}", escape("r:1"), escape("s")),
            format!("{}:{}", escape("r"), escape("1:s"))
        );
        assert!(!escape("a/b/c").contains('/'));
    }
}
