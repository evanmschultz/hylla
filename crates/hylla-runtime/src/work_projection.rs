//! Run events → the work graph: one run node, one card per step, a card's column moved as its
//! events arrive.
//!
//! The board is a PROJECTION of the work graph and the event log stays the causal record, so this
//! module writes only what the log already says. The column an event moves a card to is read from
//! the DECLARED vocabulary in `settings.db` at the moment the event is projected; nothing here
//! names a column or an event.
//!
//! Every column change is ONE guarded, versioned write through
//! [`WorkGraph::revise`](hylla_work::WorkGraph::revise): the prior window closes where the new
//! one opens, so "which column, when" stays queryable, and a card another writer moved first is
//! a typed drift rather than a silent overwrite.

use std::collections::HashMap;

use hylla_model::{NodeId, SnapshotWindow};
use hylla_settings::{SettingsDb, SettingsError};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};
use hylla_workflow::{Event, EventEmitter, EventError, EventId, EventName, EventScope};
use tokio::sync::{broadcast, oneshot};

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
    /// An event whose declaration names a board column arrived with no step key: there is no card
    /// to move, and counting it as applied would leave the board silently wrong.
    #[error("event {event:?} declares board column {column:?} but names no step to move")]
    ColumnWithoutStep {
        /// The event name.
        event: String,
        /// The column it declares.
        column: String,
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
    /// Work-graph failure, including [`WorkError::Drift`] when another writer moved a card first.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// Reading the declared vocabulary failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// Replaying the durable event log failed.
    #[error(transparent)]
    Event(#[from] EventError),
}

/// One window of a card's column history.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnWindow {
    /// The column the card sat in.
    pub column: String,
    /// When it sat there; `snapshot_end == None` is the current column.
    pub window: SnapshotWindow,
}

/// A card's full column history, oldest first.
///
/// # Errors
/// Storage failure, or a row that is not a column revision.
pub async fn column_history(
    work: &WorkGraph,
    card: &NodeId,
) -> Result<Vec<ColumnWindow>, ProjectionError> {
    Ok(work
        .history(card)
        .await?
        .into_iter()
        .map(|version| ColumnWindow {
            column: version.node.body,
            window: version.window,
        })
        .collect())
}

/// Keys become id segments, where `/` would forge another path; escaping keeps distinct run and
/// step names distinct.
fn escape(raw: &str) -> String {
    raw.replace('%', "%25")
        .replace('/', "%2F")
        .replace(':', "%3A")
}

/// The key of the card one step of one run projects to. The spawner pins a step's agent to this
/// key before the card exists, so both sides derive it here rather than agree by convention.
#[must_use]
pub fn card_key(run_id: &str, step_key: &str) -> String {
    format!("{}:{}", escape(run_id), escape(step_key))
}

/// Projects ONE run's events into the work graph.
pub struct WorkProjection {
    work: WorkGraph,
    settings: SettingsDb,
    author: Author,
    run_id: String,
    run_node: Option<NodeId>,
    /// step key → the card's version this projection last wrote; the next move is guarded on it.
    cards: HashMap<String, WorkNode>,
    /// Last event applied; the durable log is replayed after it, so ids at or before it are
    /// already projected.
    last: Option<EventId>,
    /// The run was projected by an earlier drive: its run node and cards already exist and are
    /// continued, never re-created.
    continuing: bool,
}

impl WorkProjection {
    /// A projection of `run_id` into `work`, reading the vocabulary from `settings` and writing
    /// every row as `author`, under the id `settings` keeps for that name.
    pub fn new(
        work: WorkGraph,
        settings: SettingsDb,
        author: Author,
        run_id: impl Into<String>,
    ) -> Self {
        Self {
            work: work.with_author_ids(settings.clone()),
            settings,
            author,
            run_id: run_id.into(),
            run_node: None,
            cards: HashMap::new(),
            last: None,
            continuing: false,
        }
    }

    /// Continues a run an earlier drive already projected: every event the log holds for it now
    /// counts as applied, and the run node and cards those events wrote are revised in place.
    ///
    /// Without this a resumed run replays its first drive's moves onto the board a second time,
    /// and its first card write collides with the card that drive created.
    ///
    /// # Errors
    /// Replaying the durable log failed.
    pub async fn continue_logged(&mut self, emitter: &EventEmitter) -> Result<(), ProjectionError> {
        let logged = emitter.events_after(None, Some(&self.run_id), None).await?;
        self.last = logged.items.last().map(|event| event.id.clone());
        self.continuing = true;
        Ok(())
    }

    /// The node an earlier drive wrote under `(kind, key)`, when continuing one.
    async fn prior(
        &self,
        kind: WorkNodeKind,
        key: &str,
    ) -> Result<Option<WorkNode>, ProjectionError> {
        if !self.continuing {
            return Ok(None);
        }
        let id = self.work.id_for(kind, key)?;
        match self.work.node(&id).await {
            Ok(node) => Ok(Some(node)),
            Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => Ok(None),
            Err(other) => Err(other.into()),
        }
    }

    /// The work graph written into.
    pub fn work(&self) -> &WorkGraph {
        &self.work
    }

    /// The run this projection follows.
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Follows `rx` until `done` fires, then drains the durable log for this run.
    ///
    /// `done` carries whether the drive may have started its run. A fresh projection of a drive
    /// that did not start it skips the drain: from the start of the log it would replay the
    /// moves earlier drives already placed. A continuing projection always drains, since it
    /// reads only what came after the log it continued from, such as a refused resume's own
    /// gate answer. A dropped sender drains.
    ///
    /// The host shares one broadcaster across runs, so a fresh projection waits for evidence
    /// that its drive may have started the run: a live `run_started` of its run id. Before that
    /// it applies no live event, and on a lag it only counts what the channel lost; it reads no
    /// log, since from the start of the log it would replay the moves earlier drives placed. The
    /// drain recovers what it held back. The evidence names only the run, so a `run_started`
    /// that another drive of the same run sends in this process counts too. A continuing
    /// projection needs no evidence: it reads only after the log it continued from.
    ///
    /// Once applying, a lagged receiver re-reads the durable log from the last applied event
    /// rather than skip what the channel overwrote; the log is written before broadcast, so it
    /// holds every event the channel lost. Returns the number of events the channel reported
    /// lost; a drive that started its run recovers them all.
    ///
    /// # Errors
    /// The first projection or replay failure; nothing after it is applied.
    pub async fn follow(
        &mut self,
        emitter: &EventEmitter,
        mut rx: broadcast::Receiver<Event>,
        mut done: oneshot::Receiver<bool>,
    ) -> Result<u64, ProjectionError> {
        let mut lagged = 0u64;
        let mut drain = true;
        let mut applying = self.continuing;
        loop {
            tokio::select! {
                // Live events first, so a finished run still projects in arrival order.
                biased;
                received = rx.recv() => match received {
                    Ok(event) => {
                        applying = applying || self.starts_this_run(&event);
                        if applying {
                            self.apply(&event).await?;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        lagged += missed;
                        if applying {
                            self.catch_up(emitter).await?;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                // A dropped sender means the run is over too; either way the log is final.
                ended = &mut done => {
                    drain = ended.unwrap_or(true) || self.continuing;
                    break;
                }
            }
        }
        if drain {
            self.catch_up(emitter).await?;
        }
        Ok(lagged)
    }

    /// Whether `event` is this run's `run_started`: the evidence a fresh projection waits for.
    fn starts_this_run(&self, event: &Event) -> bool {
        event.name == EventName::RunStarted && event.run_id.as_deref() == Some(self.run_id.as_str())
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
    /// An undeclared event or column, a step-lifecycle event with no declared column, an event
    /// declaring a column but naming no step, a card another writer moved first, or a work-graph
    /// write failure.
    pub async fn apply(&mut self, event: &Event) -> Result<(), ProjectionError> {
        if event.run_id.as_deref() != Some(self.run_id.as_str()) {
            return Ok(());
        }
        if self.last.as_ref().is_some_and(|last| event.id <= *last) {
            return Ok(());
        }
        let column = self.declared_column(event).await?;
        let run = self.ensure_run(event).await?;
        match (event.step_key.as_deref(), column) {
            (Some(step_key), Some(column)) => self.move_card(&run, step_key, column).await?,
            (None, Some(column)) => {
                return Err(ProjectionError::ColumnWithoutStep {
                    event: event.name.wire().to_owned(),
                    column,
                });
            }
            (_, None) => {}
        }
        self.last = Some(event.id.clone());
        Ok(())
    }

    async fn ensure_run(&mut self, event: &Event) -> Result<NodeId, ProjectionError> {
        if let Some(run) = &self.run_node {
            return Ok(run.clone());
        }
        if let Some(prior) = self.prior(WorkNodeKind::Run, &escape(&self.run_id)).await? {
            self.run_node = Some(prior.id.clone());
            return Ok(prior.id);
        }
        let node = self
            .work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Run,
                    key: escape(&self.run_id),
                    author: self.author.clone(),
                    body: event.workflow.clone().unwrap_or_default(),
                    to: Vec::new(),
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
        if !self.cards.contains_key(step_key)
            && let Some(prior) = self
                .prior(WorkNodeKind::Card, &card_key(&self.run_id, step_key))
                .await?
        {
            self.cards.insert(step_key.to_owned(), prior);
        }
        let next = match self.cards.get(step_key) {
            None => {
                self.work
                    .create(
                        NewWorkNode {
                            kind: WorkNodeKind::Card,
                            key: card_key(&self.run_id, step_key),
                            author: self.author.clone(),
                            body: column,
                            to: Vec::new(),
                        },
                        &[(WorkEdgeKind::StepOf, run.clone())],
                    )
                    .await?
            }
            Some(current) if current.body == column => return Ok(()),
            Some(current) => {
                self.work
                    .revise(current, self.author.clone(), column)
                    .await?
            }
        };
        self.cards.insert(step_key.to_owned(), next);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
    use hylla_workflow::Column;

    /// A run-scoped event whose declaration names a column is refused by name, and the event is
    /// not counted as applied: the next apply of the same event refuses again.
    #[tokio::test]
    async fn run_event_with_declared_column_and_no_step_is_refused_by_name() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = tmp.path().to_str().expect("utf8").to_owned();
        let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
            .await
            .expect("open settings.db");
        let emitter = EventEmitter::new(settings.clone(), 16);
        emitter
            .declare_event("run_poked", EventScope::Run, Some(&Column::Blocked))
            .await
            .expect("declare");
        let event = emitter
            .emit_named(
                "run_poked",
                Some("r1".into()),
                None,
                None,
                serde_json::json!({}),
            )
            .await
            .expect("emit");

        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
        cascade.push(Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            base.clone(),
        ))));
        let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs");
        let work = WorkGraph::open(&dirs, &cascade).await.expect("open work");
        let mut projection =
            WorkProjection::new(work, settings, Author::new("t").expect("author"), "r1");

        for attempt in 0..2 {
            let err = projection
                .apply(&event)
                .await
                .expect_err("a column with no step must refuse");
            assert!(
                matches!(
                    &err,
                    ProjectionError::ColumnWithoutStep { event, column }
                        if event == "run_poked" && column == "blocked"
                ),
                "attempt {attempt}: {err:?}"
            );
        }
    }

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
