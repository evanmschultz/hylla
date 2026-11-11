//! The person's unsent comments and answers (DL-738): one node per card, or
//! per question, they are writing on, so every device they use opens the
//! same draft. Each device keeps its own copy for offline writing; the copy
//! here is the one they meet.
//!
//! A draft hangs on nothing and nothing hangs on it: no `on` edge ties it to
//! its card, so a thread, a board read, a search, the board channel and
//! every agent tool, which all reach entries through their card, never meet
//! one. It names its card and question in its own record instead.
//!
//! Every save names the version it was written over. A save over a version
//! another device wrote since is refused, carrying what is there now, so the
//! caller keeps its own text and shows both: no text is lost to a conflict.

use futures::TryStreamExt;
use hylla_model::{Node, NodeId, NodeQuery, Snapshot, SnapshotPredicate};
use hylla_storage::StorageError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Author, DEVELOPER, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind, check_link_keys,
    check_recipients, decode, now_rfc3339,
};

/// One version of a draft: a save names the one it was written over.
pub type DraftVersion = Uuid;

/// The version `raw` names, as a device sends it back.
///
/// # Errors
/// [`WorkError::BadDraft`] for text that names no version.
pub fn draft_version(raw: &str) -> Result<DraftVersion, WorkError> {
    Uuid::parse_str(raw).map_err(|e| WorkError::BadDraft {
        reason: format!("{raw:?} is no draft version: {e}"),
    })
}

/// What a draft is written for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftTarget {
    /// A comment on the card.
    Comment {
        /// The card.
        card: NodeId,
    },
    /// An answer to the question, on the card it is asked on.
    Answer {
        /// The card.
        card: NodeId,
        /// The question.
        question: NodeId,
    },
}

impl DraftTarget {
    /// The card it is written on.
    #[must_use]
    pub fn card(&self) -> &NodeId {
        match self {
            Self::Comment { card } | Self::Answer { card, .. } => card,
        }
    }

    /// The question an answer draft answers; `None` for a comment.
    #[must_use]
    pub fn question(&self) -> Option<&NodeId> {
        match self {
            Self::Comment { .. } => None,
            Self::Answer { question, .. } => Some(question),
        }
    }

    /// The draft's key: one per target, so two devices writing on one card
    /// write the same node. Each id is escaped as one key segment.
    fn key(&self) -> String {
        let part = |id: &NodeId| {
            id.as_str()
                .replace('%', "%25")
                .replace('/', "%2F")
                .replace('.', "%2E")
        };
        match self {
            Self::Comment { card } => format!("comment.{}", part(card)),
            Self::Answer { card, question } => {
                format!("answer.{}.{}", part(card), part(question))
            }
        }
    }
}

/// A range of lines a file link picks, 1-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftLines {
    /// The first line.
    pub start: u32,
    /// The last line.
    pub end: u32,
}

/// What a link picked into a draft points at, as the composer picked it.
/// Nothing is resolved or attached until the draft is sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DraftLinkTarget {
    /// A board card, by id.
    Card {
        /// The card's id.
        id: String,
    },
    /// A comment, question, answer or outcome, by id.
    Comment {
        /// The entry's id.
        id: String,
    },
    /// A file on the desktop.
    File {
        /// Absolute path of the file.
        path: String,
        /// The lines; absent for the whole file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<DraftLines>,
        /// The branch to compare with when the folder's HEAD is on none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    /// A person or agent picked with "@".
    Person {
        /// The name they were picked under.
        name: String,
        /// Their board identity, when the picker knew it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
}

/// One link the draft's text makes: the text holds `[label](./ref/<key>)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftLink {
    /// Unique within the draft.
    pub key: String,
    /// What it points at.
    pub target: DraftLinkTarget,
}

/// What a draft node records beside its text and whom it goes to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftRecord {
    /// The card it is written on.
    pub card: NodeId,
    /// The question an answer draft answers; absent for a comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<NodeId>,
    /// The links picked into its text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<DraftLink>,
    /// When it was last saved, RFC 3339 in UTC.
    pub at: String,
    /// Sent or thrown away: the node stays, holding nothing, so the next
    /// draft on the same card or question is a new version of it, anchored
    /// as every save is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cleared: bool,
}

impl DraftRecord {
    /// Refuses a record that could not say what it is for.
    pub(crate) fn check(&self) -> Result<(), WorkError> {
        let bad = |reason: String| Err(WorkError::BadDraft { reason });
        if WorkNodeKind::of_id(&self.card) != Some(WorkNodeKind::Card) {
            return bad(format!("{} is not a card's id", self.card));
        }
        if let Some(question) = &self.question
            && WorkNodeKind::of_id(question) != Some(WorkNodeKind::Question)
        {
            return bad(format!("{question} is not a question's id"));
        }
        check_link_keys(self.links.iter().map(|l| l.key.as_str()))?;
        if time::OffsetDateTime::parse(&self.at, &time::format_description::well_known::Rfc3339)
            .is_err()
        {
            return bad(format!("its time {:?} is not RFC 3339", self.at));
        }
        Ok(())
    }

    fn target(&self) -> DraftTarget {
        match &self.question {
            None => DraftTarget::Comment {
                card: self.card.clone(),
            },
            Some(question) => DraftTarget::Answer {
                card: self.card.clone(),
                question: question.clone(),
            },
        }
    }
}

/// What the person has written so far.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DraftText {
    /// The text, as typed.
    pub text: String,
    /// Whom they picked, by name; may be no one yet.
    pub to: Vec<String>,
    /// The links picked into the text.
    pub links: Vec<DraftLink>,
}

/// One kept draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// What it is written for.
    pub target: DraftTarget,
    /// What it holds.
    pub content: DraftText,
    /// This version of it: a save names it to be written over.
    pub version: Uuid,
    /// When it was saved, RFC 3339 in UTC.
    pub at: String,
}

fn draft_of(node: WorkNode) -> Result<Draft, WorkError> {
    let record = node.draft.ok_or_else(|| WorkError::Corrupt {
        id: node.id.clone(),
        reason: "a draft node carries no record".to_owned(),
    })?;
    Ok(Draft {
        target: record.target(),
        content: DraftText {
            text: node.body,
            to: node.to,
            links: record.links,
        },
        version: node.uuid,
        at: record.at,
    })
}

/// A save or a removal refused.
#[derive(Debug, thiserror::Error)]
pub enum DraftError {
    /// Another device saved or removed the draft since this one read it.
    /// What is there now rides along, so the caller can show both texts.
    #[error("The draft changed on the other device. Your text is kept here.")]
    Stale {
        /// The draft as it is now; `None` once it was removed.
        current: Option<Box<Draft>>,
    },
    /// The card it is written for was deleted, and its drafts with it: no
    /// later save can land, so the caller stops trying and keeps the text.
    #[error("This card was deleted, so the draft is no longer kept on the board.")]
    Gone,
    /// The card it is written for is archived: nothing is written until the
    /// person unarchives it, and the caller keeps the text.
    #[error("This card is archived. Unarchive it to keep writing.")]
    Archived,
    /// The card or question it is written for, or its text, was refused.
    #[error(transparent)]
    Work(#[from] WorkError),
}

impl WorkGraph {
    fn draft_id(&self, target: &DraftTarget) -> Result<NodeId, WorkError> {
        self.id_for(WorkNodeKind::Draft, &target.key())
    }

    /// The draft for `target` as it stands, with its stored row, or `None`.
    async fn draft_row(&self, target: &DraftTarget) -> Result<Option<(Node, WorkNode)>, WorkError> {
        let id = self.draft_id(target)?;
        match self.storage.get_node(&self.scope, &id).await {
            Ok(row) => {
                let node = decode(&row)?;
                if node.kind != WorkNodeKind::Draft {
                    return Err(WorkError::WrongKind {
                        id,
                        expected: WorkNodeKind::Draft,
                        found: node.kind,
                    });
                }
                Ok(Some((row, node)))
            }
            Err(StorageError::NodeNotFound { .. }) => Ok(None),
            Err(other) => Err(other.into()),
        }
    }

    /// The draft nodes written for `card` or one of its `questions`, a
    /// cleared one included: they are for that card alone, so a delete of
    /// the card takes them with it.
    ///
    /// A target with no draft yet gets an empty, cleared one first. The
    /// delete anchors every one of them, so a first draft saved after this
    /// read writes over an anchored row and refuses the delete, and one
    /// saved after the delete meets a closed row and is refused. With no row
    /// to anchor, such a draft would stay open on the closed card.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub(crate) async fn drafts_on(
        &self,
        card: &NodeId,
        questions: impl IntoIterator<Item = &NodeId>,
    ) -> Result<Vec<NodeId>, WorkError> {
        let mut targets = vec![DraftTarget::Comment { card: card.clone() }];
        targets.extend(questions.into_iter().map(|question| DraftTarget::Answer {
            card: card.clone(),
            question: question.clone(),
        }));
        let mut ids = Vec::new();
        for target in &targets {
            if let Some((_, node)) = self.draft_row(target).await? {
                ids.push(node.id);
                continue;
            }
            let mut held = WorkNode::fresh(
                self.draft_id(target)?,
                WorkNodeKind::Draft,
                Author::new(DEVELOPER)?,
                String::new(),
            );
            held.draft = Some(DraftRecord {
                card: target.card().clone(),
                question: target.question().cloned(),
                links: Vec::new(),
                at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
                cleared: true,
            });
            match self.insert(held, &target.key(), &[]).await {
                Ok(node) => ids.push(node.id),
                // A first save landed since the read above: its row is the one
                // to anchor.
                Err(WorkError::AlreadyExists { .. }) => {
                    if let Some((_, node)) = self.draft_row(target).await? {
                        ids.push(node.id);
                    }
                }
                Err(other) => return Err(other),
            }
        }
        Ok(ids)
    }

    /// The person's draft for `target`, or `None` when there is none.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub async fn draft(&self, target: &DraftTarget) -> Result<Option<Draft>, WorkError> {
        self.draft_row(target)
            .await?
            .and_then(|(_, node)| kept(node))
            .map(draft_of)
            .transpose()
    }

    /// Refuses a target that is no card on the board, or a question that is
    /// not on that card; the card as read.
    async fn check_target(&self, target: &DraftTarget) -> Result<WorkNode, WorkError> {
        let card = self.read_node(target.card()).await?;
        if card.kind != WorkNodeKind::Card {
            return Err(WorkError::WrongKind {
                id: card.id,
                expected: WorkNodeKind::Card,
                found: card.kind,
            });
        }
        if card.column.is_none() {
            return Err(WorkError::NotABoardCard { id: card.id });
        }
        if let Some(question) = target.question() {
            let asked = self.read_node(question).await?;
            if asked.kind != WorkNodeKind::Question {
                return Err(WorkError::WrongKind {
                    id: asked.id,
                    expected: WorkNodeKind::Question,
                    found: asked.kind,
                });
            }
            if self.entry_card(question).await?.as_ref() != Some(target.card()) {
                return Err(WorkError::BadDraft {
                    reason: format!("{question} is not asked on {}", target.card()),
                });
            }
        }
        Ok(card)
    }

    /// Whether `card` was on the board once and is not now: deleted, rather
    /// than an id that never named a card.
    async fn card_deleted(&self, card: &NodeId) -> Result<bool, WorkError> {
        match self.storage.get_node(&self.scope, card).await {
            Ok(_) => return Ok(false),
            Err(StorageError::NodeNotFound { .. }) => {}
            Err(other) => return Err(other.into()),
        }
        // Read only on a refusal, so a scan of the cards' history is
        // affordable; storage has no read of one id's closed versions.
        let mut rows = self.storage.nodes(NodeQuery {
            scope: Some(self.scope.clone()),
            kinds: vec![WorkNodeKind::Card.as_str().into()],
            snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::committed(0)?)),
            ..NodeQuery::default()
        });
        while let Some(row) = rows.try_next().await? {
            if &row.core.id == card {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Saves the person's draft for `target` over the version `base` they
    /// read, `None` for none. A draft keeps any text, blank included, and
    /// whomever was picked, no one included: nothing is sent until it is.
    ///
    /// # Errors
    /// [`DraftError::Stale`], with the draft as it is now, when another save
    /// or a removal landed since `base`; [`DraftError::Gone`] for a card
    /// deleted since; [`DraftError::Archived`] for an archived card, which
    /// keeps what it held; [`WorkError::TooLong`] for text over
    /// `limits`; [`WorkError::BadRecipient`] for a name a reader could not
    /// tell apart; a target that is no card, or a question not on it; or
    /// storage failure.
    pub async fn draft_save(
        &self,
        target: &DraftTarget,
        content: DraftText,
        base: Option<Uuid>,
        limits: &WorkLimits,
    ) -> Result<Draft, DraftError> {
        match self.check_target(target).await {
            Ok(card) if card.archived => return Err(DraftError::Archived),
            Ok(_) => {}
            Err(WorkError::Storage(StorageError::NodeNotFound { .. }))
                if self.card_deleted(target.card()).await? =>
            {
                return Err(DraftError::Gone);
            }
            Err(other) => return Err(other.into()),
        }
        if !content.text.trim().is_empty() {
            limits.check_body("draft", &content.text)?;
        }
        check_recipients(&content.to)?;
        check_link_keys(content.links.iter().map(|l| l.key.as_str())).map_err(WorkError::from)?;
        let record = |at: String| DraftRecord {
            card: target.card().clone(),
            question: target.question().cloned(),
            links: content.links.clone(),
            at,
            cleared: false,
        };
        let at = now_rfc3339().map_err(|reason| WorkError::Clock { reason })?;
        let read = self.draft_row(target).await?.map(|(_, node)| node);
        let open = read.as_ref().is_some_and(|n| !is_cleared(n));
        match (read, base) {
            (None, None) => {
                let mut fresh = WorkNode::fresh(
                    self.draft_id(target)?,
                    WorkNodeKind::Draft,
                    Author::new(DEVELOPER)?,
                    content.text.clone(),
                );
                fresh.to = content.to.clone();
                fresh.draft = Some(record(at));
                match self.insert(fresh, &target.key(), &[]).await {
                    Ok(node) => Ok(draft_of(node)?),
                    // Another device saved the first version first.
                    Err(WorkError::AlreadyExists { .. }) => Err(self.stale(target).await?),
                    Err(other) => Err(other.into()),
                }
            }
            // A first draft over one sent or thrown away, or a save over the
            // version this device read.
            (Some(node), None) if !open => {
                self.draft_over(target, node, &content, record(at)).await
            }
            (Some(node), Some(base)) if open && node.uuid == base => {
                self.draft_over(target, node, &content, record(at)).await
            }
            _ => Err(self.stale(target).await?),
        }
    }

    /// Writes `content` over `read`, anchored on it: a rival that wrote first
    /// makes this one stale.
    async fn draft_over(
        &self,
        target: &DraftTarget,
        read: WorkNode,
        content: &DraftText,
        record: DraftRecord,
    ) -> Result<Draft, DraftError> {
        let mut next = read.clone();
        next.body = content.text.clone();
        next.to = content.to.clone();
        next.draft = Some(record);
        next.uuid = Uuid::new_v4();
        match self
            .land_revisions(vec![(read, next.clone())], Vec::new(), None, None)
            .await
        {
            Ok(()) => Ok(draft_of(next)?),
            Err(e) if overtaken(&e) => Err(self.stale(target).await?),
            Err(other) => Err(other.into()),
        }
    }

    /// The refusal of a write another device overtook, with the draft as it
    /// is now.
    async fn stale(&self, target: &DraftTarget) -> Result<DraftError, WorkError> {
        Ok(DraftError::Stale {
            current: self.draft(target).await?.map(Box::new),
        })
    }

    /// Removes the person's draft for `target`, as once it is sent or they
    /// throw it away, when it is still the version `base` they read. One
    /// already gone is passed over.
    ///
    /// # Errors
    /// [`DraftError::Stale`] when another device saved it since, so its newer
    /// text stays; a malformed row or storage failure.
    pub async fn draft_clear(&self, target: &DraftTarget, base: Uuid) -> Result<(), DraftError> {
        let Some((_, node)) = self.draft_row(target).await? else {
            return Ok(());
        };
        if is_cleared(&node) {
            return Ok(());
        }
        if node.uuid != base {
            return Err(self.stale(target).await?);
        }
        self.clear_over(target, node).await
    }

    /// Empties the draft `node` as read, anchored on it: a rival that wrote
    /// first leaves its newer text, refused as stale, or its removal, passed
    /// over.
    async fn clear_over(&self, target: &DraftTarget, node: WorkNode) -> Result<(), DraftError> {
        let record = DraftRecord {
            links: Vec::new(),
            at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
            cleared: true,
            ..node.draft.clone().ok_or_else(|| WorkError::Corrupt {
                id: node.id.clone(),
                reason: "a draft node carries no record".to_owned(),
            })?
        };
        let mut next = node.clone();
        next.body = String::new();
        next.to = Vec::new();
        next.draft = Some(record);
        next.uuid = Uuid::new_v4();
        match self
            .land_revisions(vec![(node, next)], Vec::new(), None, None)
            .await
        {
            Ok(()) => Ok(()),
            // Another device wrote first: removed already, or newer text,
            // which stays.
            Err(e) if overtaken(&e) => match self.draft(target).await? {
                None => Ok(()),
                Some(current) => Err(DraftError::Stale {
                    current: Some(Box::new(current)),
                }),
            },
            Err(other) => Err(other.into()),
        }
    }
}

/// Whether `node` is a draft sent or thrown away.
fn is_cleared(node: &WorkNode) -> bool {
    node.draft.as_ref().is_some_and(|r| r.cleared)
}

/// `node` while it holds a draft; `None` once that was sent or thrown away.
fn kept(node: WorkNode) -> Option<WorkNode> {
    (!is_cleared(&node)).then_some(node)
}

/// Whether `e` is another writer's version landing first.
fn overtaken(e: &WorkError) -> bool {
    matches!(
        e,
        WorkError::Drift { .. }
            | WorkError::Storage(StorageError::CasDrift { .. } | StorageError::NodeNotFound { .. })
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(raw: &str) -> NodeId {
        serde_json::from_value(serde_json::Value::String(raw.to_owned())).expect("id")
    }

    fn record() -> DraftRecord {
        DraftRecord {
            card: id("hylla.work@main/card/plan"),
            question: Some(id("hylla.work@main/question/ask")),
            links: Vec::new(),
            at: "2026-10-26T12:00:00Z".to_owned(),
            cleared: false,
        }
    }

    /// A stored record that could not say what it is for is refused as it
    /// is read: a card id that names no card, a question id that names no
    /// question, a link key repeated, or a time that is none.
    #[test]
    fn a_record_that_cannot_say_what_it_is_for_is_refused() {
        assert!(record().check().is_ok(), "the control reads");
        let link = DraftLink {
            key: "k".into(),
            target: DraftLinkTarget::Card { id: "x".into() },
        };
        for (what, bad) in [
            (
                "card",
                DraftRecord {
                    card: id("hylla.work@main/question/ask"),
                    ..record()
                },
            ),
            (
                "question",
                DraftRecord {
                    question: Some(id("hylla.work@main/card/plan")),
                    ..record()
                },
            ),
            (
                "links",
                DraftRecord {
                    links: vec![link.clone(), link],
                    ..record()
                },
            ),
            (
                "time",
                DraftRecord {
                    at: "yesterday".into(),
                    ..record()
                },
            ),
        ] {
            assert!(bad.check().is_err(), "{what}: {bad:?}");
        }
    }

    /// A work graph in memory with one board card, and the declared limits.
    async fn graph_with_card() -> (WorkGraph, NodeId, WorkLimits) {
        let storage =
            hylla_storage_sqlite::SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
                .await
                .expect("open");
        let work = WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema");
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                .expect("limits definition"),
        );
        let limits = WorkLimits::resolve(&cascade).expect("limits");
        let card = work
            .create_card(
                crate::NewCard {
                    key: "plan".to_owned(),
                    author: Author::new("orchestrator").expect("author"),
                    title: "plan".to_owned(),
                    column: "todo".to_owned(),
                    body: "body".to_owned(),
                    to: Vec::new(),
                },
                &crate::DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("card");
        (work, card.id, limits)
    }

    fn words(text: &str) -> DraftText {
        DraftText {
            text: text.to_owned(),
            ..DraftText::default()
        }
    }

    /// A save or a removal written over a version another device replaced
    /// meanwhile is refused with that device's text, which stays; a removal
    /// over one another device removed meanwhile is passed over.
    #[tokio::test]
    async fn a_write_over_a_version_replaced_meanwhile_keeps_the_newer_one() {
        let (work, card, limits) = graph_with_card().await;
        let target = DraftTarget::Comment { card };
        let first = work
            .draft_save(&target, words("one"), None, &limits)
            .await
            .expect("first");
        let (_, read) = work.draft_row(&target).await.expect("row").expect("kept");
        let second = work
            .draft_save(&target, words("two"), Some(first.version), &limits)
            .await
            .expect("second");
        let record = read.draft.clone().expect("record");

        let saved = work
            .draft_over(&target, read.clone(), &words("three"), record)
            .await;
        assert!(
            matches!(&saved, Err(DraftError::Stale { current: Some(now) }) if now.content.text == "two"),
            "{saved:?}"
        );
        let cleared = work.clear_over(&target, read.clone()).await;
        assert!(
            matches!(&cleared, Err(DraftError::Stale { current: Some(now) }) if now.content.text == "two"),
            "{cleared:?}"
        );
        assert_eq!(
            work.draft(&target)
                .await
                .expect("read")
                .map(|d| d.content.text),
            Some("two".to_owned())
        );

        work.draft_clear(&target, second.version)
            .await
            .expect("removed");
        work.clear_over(&target, read)
            .await
            .expect("a removal over one removed meanwhile is passed over");
    }

    /// A removed draft keeps nothing it held: no text, no one, no link, and
    /// the time it was removed.
    #[tokio::test]
    async fn a_removed_draft_keeps_nothing_it_held() {
        let (work, card, limits) = graph_with_card().await;
        let target = DraftTarget::Comment { card };
        let saved = work
            .draft_save(
                &target,
                DraftText {
                    text: "with a link".to_owned(),
                    to: vec!["planner".to_owned()],
                    links: vec![DraftLink {
                        key: "k".to_owned(),
                        target: DraftLinkTarget::Card { id: "x".to_owned() },
                    }],
                },
                None,
                &limits,
            )
            .await
            .expect("saved");
        work.draft_clear(&target, saved.version)
            .await
            .expect("removed");
        let (_, node) = work.draft_row(&target).await.expect("row").expect("kept");
        assert!(node.body.is_empty() && node.to.is_empty(), "{node:?}");
        let record = node.draft.expect("record");
        assert!(record.cleared);
        assert!(record.links.is_empty(), "{record:?}");
        assert_ne!(record.at, saved.at, "the time it was removed");
    }

    /// A version a device sends back reads as the one it was handed, and
    /// text that is no version is refused.
    #[test]
    fn a_version_reads_back_and_text_that_is_none_is_refused() {
        let made = Uuid::new_v4();
        assert_eq!(draft_version(&made.to_string()).expect("reads"), made);
        assert!(matches!(
            draft_version("no-such-version"),
            Err(WorkError::BadDraft { .. })
        ));
    }
}
