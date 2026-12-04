//! The person's unsent comments and answers: one node per card, or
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

/// Every draft a retire of `card` takes: its comment draft and an answer
/// draft per question on it. They are written for that card alone, so they
/// go with it. A kept one, a cleared one included, is anchored and closed.
/// One with no row is named absent, which the retire's own write checks
/// without writing anything: a first draft saved after the retire's read
/// refuses the retire. A first draft saved after the retire is refused by
/// its own write, which requires the card still open.
pub(crate) fn drafts_on(
    card: &NodeId,
    questions: impl IntoIterator<Item = NodeId>,
) -> Vec<DraftTarget> {
    let mut targets = vec![DraftTarget::Comment { card: card.clone() }];
    targets.extend(questions.into_iter().map(|question| DraftTarget::Answer {
        card: card.clone(),
        question,
    }));
    targets
}

impl WorkGraph {
    pub(crate) fn draft_id(&self, target: &DraftTarget) -> Result<NodeId, WorkError> {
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
            (None, None) => self.first_draft(target, &content, record(at)).await,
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

    /// Writes the first draft for `target`, over no row, only while its card
    /// and question are still open when the write runs: the check before it
    /// proves nothing once a delete or purge can close them first.
    async fn first_draft(
        &self,
        target: &DraftTarget,
        content: &DraftText,
        record: DraftRecord,
    ) -> Result<Draft, DraftError> {
        let mut fresh = WorkNode::fresh(
            self.draft_id(target)?,
            WorkNodeKind::Draft,
            Author::new(DEVELOPER)?,
            content.text.clone(),
        );
        fresh.to = content.to.clone();
        fresh.draft = Some(record);
        let under = std::iter::once(target.card().clone())
            .chain(target.question().cloned())
            .collect();
        match self.insert_under(fresh, &target.key(), under).await {
            Ok(node) => Ok(draft_of(node)?),
            // Another device saved the first version first.
            Err(WorkError::AlreadyExists { .. }) => Err(self.stale(target).await?),
            Err(WorkError::Storage(StorageError::NodeNotFound { .. }))
                if self.card_deleted(target.card()).await? =>
            {
                Err(DraftError::Gone)
            }
            // The question it answers closed since the check: the thread it
            // was written for is gone, as for a deleted card.
            Err(WorkError::Storage(StorageError::NodeNotFound { id, .. }))
                if target.question() == Some(&id) =>
            {
                Err(DraftError::Gone)
            }
            Err(other) => Err(other.into()),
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
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
            hylla_storage_sqlite::StoreRole::Work,
        )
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

    /// A card with one question on it, and its comment and answer targets.
    async fn card_with_question() -> (WorkGraph, NodeId, [DraftTarget; 2], WorkLimits) {
        let (work, card, limits) = graph_with_card().await;
        let question = work
            .ask(
                &card,
                crate::NewQuestion {
                    key: "why".to_owned(),
                    author: Author::new("orchestrator").expect("author"),
                    title: "why".to_owned(),
                    body: "why?".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                &limits,
                &[],
            )
            .await
            .expect("ask");
        let targets = [
            DraftTarget::Comment { card: card.clone() },
            DraftTarget::Answer {
                card: card.clone(),
                question: question.id,
            },
        ];
        (work, card, targets, limits)
    }

    async fn archive(work: &WorkGraph, card: &NodeId) {
        let read = work.node(card).await.expect("read card");
        work.archive_card(&read, Author::new("orchestrator").expect("author"))
            .await
            .expect("archive");
    }

    async fn plan(work: &WorkGraph) -> crate::ArchivePurgePlan {
        let policy = crate::ArchivePurgePolicy::new(vec!["developer".into()], Vec::new())
            .expect("policy")
            .with_declaration(hylla_settings::shipped_archive_purge().expect("declaration"));
        work.plan_archive_purge(&policy).await.expect("plan")
    }

    /// The first save of a draft whose card check passed before the card was
    /// archived: it writes over no row, as `draft_save` does.
    async fn first_save(
        work: &WorkGraph,
        target: &DraftTarget,
        text: &str,
    ) -> Result<Draft, DraftError> {
        let record = DraftRecord {
            card: target.card().clone(),
            question: target.question().cloned(),
            links: Vec::new(),
            at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
            cleared: false,
        };
        work.first_draft(target, &words(text), record).await
    }

    /// Every row of `kind` ever written, closed history included.
    async fn ever(work: &WorkGraph, kind: WorkNodeKind) -> Vec<Node> {
        work.storage
            .nodes(NodeQuery {
                scope: Some(work.scope.clone()),
                kinds: vec![kind.as_str().into()],
                snapshot: Some(SnapshotPredicate::AtOrAfter(
                    Snapshot::committed(0).expect("zero"),
                )),
                ..NodeQuery::default()
            })
            .try_collect()
            .await
            .expect("history")
    }

    fn refused(outcome: &Result<crate::ArchivePurgeResult, WorkError>) -> bool {
        matches!(
            outcome,
            Err(WorkError::Storage(StorageError::CasDrift { .. }))
        )
    }

    /// A first draft that lands after the purge was planned refuses the whole
    /// purge, which writes nothing: the card stays, and so does the draft.
    #[tokio::test]
    async fn a_first_draft_saved_after_planning_refuses_the_purge_and_writes_nothing() {
        for which in 0..2 {
            let (work, card, targets, _) = card_with_question().await;
            archive(&work, &card).await;
            let plan = plan(&work).await;
            first_save(&work, &targets[which], "typed late")
                .await
                .expect("the save lands");
            let before = work.head().await.expect("head").at();
            let outcome = work.execute_archive_purge(&plan).await;
            assert!(refused(&outcome), "{which}: {outcome:?}");
            assert_eq!(work.head().await.expect("head").at(), before, "{which}");
            assert!(work.node(&card).await.is_ok(), "{which}: the card stays");
            assert_eq!(
                work.draft(&targets[which])
                    .await
                    .expect("read")
                    .map(|d| d.content.text),
                Some("typed late".to_owned()),
                "{which}"
            );
            assert_eq!(
                ever(&work, WorkNodeKind::Draft).await.len(),
                1,
                "{which}: no row of the other target was written"
            );
        }
    }

    /// A first draft whose card check passed before the purge, and which
    /// reaches storage after it, is refused as gone: its card is no longer
    /// open when the save's own write runs. Nothing is written.
    #[tokio::test]
    async fn a_first_draft_saved_after_the_purge_is_refused_as_gone() {
        let (work, card, targets, limits) = card_with_question().await;
        archive(&work, &card).await;
        let plan = plan(&work).await;
        work.execute_archive_purge(&plan).await.expect("purge");
        let after = work.head().await.expect("head").at();
        for target in &targets {
            let late = first_save(&work, target, "too late").await;
            assert!(
                matches!(late, Err(DraftError::Gone)),
                "{target:?}: {late:?}"
            );
            assert!(matches!(
                work.draft_save(target, words("too late"), None, &limits)
                    .await,
                Err(DraftError::Gone)
            ));
            assert_eq!(work.draft(target).await.expect("read"), None);
        }
        assert_eq!(work.head().await.expect("head").at(), after);
        assert!(
            ever(&work, WorkNodeKind::Draft).await.is_empty(),
            "no draft row, open or closed"
        );
    }

    /// A first answer draft whose question closed after the save's checks,
    /// while its card stays open, is refused by its own write as gone, the
    /// same as on a deleted card; nothing is written.
    #[tokio::test]
    async fn a_first_answer_draft_on_a_closed_question_is_refused() {
        let (work, card, targets, _) = card_with_question().await;
        let question = targets[1].question().expect("an answer").clone();
        let row = work
            .storage
            .get_node(&work.scope, &question)
            .await
            .expect("question row");
        let edges = work
            .open_edges(Some(&question), None)
            .await
            .expect("question edges");
        let (_, closed) = work
            .land_forward(|at| {
                Ok((
                    hylla_model::ChangeSet {
                        scope: work.scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes: vec![Node {
                            version: row.version.close(at)?,
                            ..row.clone()
                        }],
                        edges: edges
                            .iter()
                            .map(|edge| {
                                Ok(hylla_model::Edge {
                                    version: edge.version.close(at)?,
                                    ..edge.clone()
                                })
                            })
                            .collect::<Result<_, WorkError>>()?,
                    },
                    hylla_storage::CasExpectation {
                        node_id: question.clone(),
                        expected_snapshot_start: row.version.snapshot_start,
                        intent: hylla_storage::CasIntent::Retire {
                            anchors: std::collections::BTreeMap::from([(
                                question.clone(),
                                hylla_storage::RetireAnchor {
                                    expected_snapshot_start: row.version.snapshot_start,
                                    expected_content_hash: row.core.content_fingerprint(),
                                },
                            )]),
                            absent: std::collections::BTreeSet::new(),
                            creates: std::collections::BTreeSet::new(),
                        },
                    },
                ))
            })
            .await
            .expect("close the question");
        closed.expect("the question closes");
        assert!(work.node(&card).await.is_ok(), "the card stays open");

        let before = work.head().await.expect("head").at();
        let late = first_save(&work, &targets[1], "an answer too late").await;
        assert!(matches!(&late, Err(DraftError::Gone)), "{late:?}");
        assert_eq!(work.head().await.expect("head").at(), before);
        assert!(ever(&work, WorkNodeKind::Draft).await.is_empty());
    }

    /// A create that must stay under open nodes takes no rider: a group
    /// write would carry no such requirement, so it is refused before any
    /// write rather than dropped.
    #[tokio::test]
    async fn a_create_under_open_nodes_refuses_a_rider() {
        let (work, card, targets, _) = card_with_question().await;
        let draft = |target: &DraftTarget| {
            let mut node = WorkNode::fresh(
                work.draft_id(target).expect("id"),
                WorkNodeKind::Draft,
                Author::new(DEVELOPER).expect("author"),
                "words".to_owned(),
            );
            node.draft = Some(DraftRecord {
                card: target.card().clone(),
                question: target.question().cloned(),
                links: Vec::new(),
                at: "2026-10-26T12:00:00Z".to_owned(),
                cleared: false,
            });
            node
        };
        let before = work.head().await.expect("head").at();
        let rider = crate::Rider {
            node: draft(&targets[1]),
            key: targets[1].key(),
            links: Vec::new(),
        };
        let refused = work
            .insert_guarded(
                draft(&targets[0]),
                &targets[0].key(),
                &[],
                vec![rider],
                None,
                std::collections::BTreeSet::from([card]),
            )
            .await;
        assert!(
            matches!(refused, Err(WorkError::Corrupt { .. })),
            "{refused:?}"
        );
        assert_eq!(work.head().await.expect("head").at(), before);
    }

    /// Every read pinned at or before the head a purge was planned at reads
    /// the same after the purge as before it, once each window's end is read
    /// as known at that head: the purge writes nothing into the past, not
    /// even for drafts it refuses later saves of.
    #[tokio::test]
    async fn a_purge_leaves_every_read_at_the_old_head_unchanged() {
        let (work, card, targets, limits) = card_with_question().await;
        work.draft_save(&targets[0], words("kept"), None, &limits)
            .await
            .expect("a kept draft");
        archive(&work, &card).await;
        let old = work.head().await.expect("head").at();
        // What was known at the old head: an end recorded after it is a
        // later fact, so the row reads as still open there.
        let known = |window: hylla_model::SnapshotWindow| hylla_model::SnapshotWindow {
            snapshot_end: window.snapshot_end.filter(|end| *end <= old),
            ..window
        };
        let reads = |at: Snapshot| {
            let work = &work;
            async move {
                let mut nodes: Vec<Node> = Vec::new();
                for predicate in [SnapshotPredicate::At(at), SnapshotPredicate::AtOrBefore(at)] {
                    let mut rows: Vec<Node> = work
                        .storage
                        .nodes(NodeQuery {
                            scope: Some(work.scope.clone()),
                            snapshot: Some(predicate),
                            ..NodeQuery::default()
                        })
                        .try_collect()
                        .await
                        .expect("nodes");
                    rows.sort_by(|a, b| {
                        (a.core.id.as_str(), a.version.snapshot_start)
                            .cmp(&(b.core.id.as_str(), b.version.snapshot_start))
                    });
                    nodes.extend(rows.into_iter().map(|row| Node {
                        version: known(row.version),
                        ..row
                    }));
                }
                let mut edges: Vec<hylla_model::Edge> = work
                    .storage
                    .edges(hylla_model::EdgeQuery {
                        scope: Some(work.scope.clone()),
                        snapshot: Some(SnapshotPredicate::At(at)),
                        ..hylla_model::EdgeQuery::default()
                    })
                    .try_collect()
                    .await
                    .expect("edges");
                edges.sort_by(|a, b| {
                    (a.from.as_str(), a.to.as_str()).cmp(&(b.from.as_str(), b.to.as_str()))
                });
                let edges: Vec<hylla_model::Edge> = edges
                    .into_iter()
                    .map(|edge| hylla_model::Edge {
                        version: known(edge.version),
                        ..edge
                    })
                    .collect();
                let head = work.head_at(at).await.expect("head at");
                let mut ids = Vec::new();
                for kind in [
                    WorkNodeKind::Card,
                    WorkNodeKind::Question,
                    WorkNodeKind::Draft,
                    WorkNodeKind::AttachmentCleanup,
                ] {
                    ids.push(head.ids_of(kind));
                }
                (nodes, edges, head.row_count(), head.edge_count(), ids)
            }
        };
        let earlier = Snapshot::committed(old.band() - 1).expect("earlier");
        let before = (reads(old).await, reads(earlier).await);
        let purge = plan(&work).await;
        work.execute_archive_purge(&purge).await.expect("purge");
        assert!(work.head().await.expect("head").at() > old);
        let after = (reads(old).await, reads(earlier).await);
        assert!(before == after, "a read at or before {old:?} changed");
    }

    /// A kept draft written over after the purge was planned refuses the
    /// whole purge, which writes nothing.
    #[tokio::test]
    async fn a_draft_updated_after_planning_refuses_the_purge_and_writes_nothing() {
        let (work, card, targets, limits) = card_with_question().await;
        work.draft_save(&targets[0], words("first"), None, &limits)
            .await
            .expect("saved while live");
        archive(&work, &card).await;
        let plan = plan(&work).await;
        let (_, read) = work
            .draft_row(&targets[0])
            .await
            .expect("row")
            .expect("kept");
        let mut next = read.clone();
        next.body = "second".to_owned();
        next.uuid = Uuid::new_v4();
        work.land_revisions(vec![(read, next)], Vec::new(), None, None)
            .await
            .expect("another device writes over it");
        let before = work.head().await.expect("head").at();
        let outcome = work.execute_archive_purge(&plan).await;
        assert!(refused(&outcome), "{outcome:?}");
        assert_eq!(work.head().await.expect("head").at(), before);
        assert!(work.node(&card).await.is_ok());
        assert_eq!(
            work.draft(&targets[0])
                .await
                .expect("read")
                .map(|d| d.content.text),
            Some("second".to_owned())
        );
        let answer = work.draft_id(&targets[1]).expect("id");
        assert!(
            ever(&work, WorkNodeKind::Draft)
                .await
                .iter()
                .all(|row| row.core.id != answer),
            "the refused purge wrote no answer draft row"
        );
    }

    /// Any anchor that moved since planning — the card, a thread entry, an
    /// edge onto the card, a user read of it — refuses the purge, which
    /// writes no draft row.
    #[tokio::test]
    async fn a_stale_anchor_refuses_the_purge_and_writes_no_draft_row() {
        let author = || Author::new("orchestrator").expect("author");
        for case in ["card", "entry", "edge", "user read"] {
            let (work, card, _, _) = card_with_question().await;
            archive(&work, &card).await;
            let plan = plan(&work).await;
            match case {
                "card" => {
                    let read = work.node(&card).await.expect("read");
                    work.unarchive_card(&read, author())
                        .await
                        .expect("unarchive");
                }
                "entry" => {
                    work.create(
                        crate::NewWorkNode {
                            kind: WorkNodeKind::Comment,
                            key: "late".into(),
                            author: author(),
                            body: "arrived after planning".into(),
                            to: Vec::new(),
                        },
                        &[(crate::WorkEdgeKind::On, card.clone())],
                    )
                    .await
                    .expect("late comment");
                }
                "edge" => {
                    let live = work
                        .create_card(
                            crate::NewCard {
                                key: "live".to_owned(),
                                author: author(),
                                title: "live".to_owned(),
                                column: "todo".to_owned(),
                                body: "body".to_owned(),
                                to: Vec::new(),
                            },
                            &crate::DeclaredColumns::new(["todo"]).expect("columns"),
                        )
                        .await
                        .expect("live card");
                    work.create(
                        crate::NewWorkNode {
                            kind: WorkNodeKind::Comment,
                            key: "reference".into(),
                            author: author(),
                            body: "points at the archived card".into(),
                            to: Vec::new(),
                        },
                        &[
                            (crate::WorkEdgeKind::On, live.id),
                            (crate::WorkEdgeKind::RefersTo, card.clone()),
                        ],
                    )
                    .await
                    .expect("late reference");
                }
                _ => {
                    work.record_user_read(
                        &card,
                        &crate::ReadDevice::new("0123456789abcdef0123456789abcdef")
                            .expect("device"),
                        crate::UserReadAction::Read,
                        &Author::new(DEVELOPER).expect("developer"),
                    )
                    .await
                    .expect("late read");
                }
            }
            let before = work.head().await.expect("head").at();
            let outcome = work.execute_archive_purge(&plan).await;
            assert!(refused(&outcome), "{case}: {outcome:?}");
            assert_eq!(work.head().await.expect("head").at(), before, "{case}");
            assert!(work.node(&card).await.is_ok(), "{case}");
            assert!(
                ever(&work, WorkNodeKind::Draft).await.is_empty(),
                "{case}: a refused purge wrote a draft row"
            );
        }
    }

    /// A refused purge writes no attachment cleanup journal; one that lands
    /// writes it in the same write, already marked retired.
    #[tokio::test]
    async fn a_refused_purge_writes_no_cleanup_journal() {
        let (work, card, _, _) = card_with_question().await;
        let files = tempfile::tempdir().expect("files");
        let path = files.path().join("kept.txt");
        std::fs::write(&path, b"attached bytes").expect("bytes");
        let file = crate::AttachmentFile::probe(
            &path,
            None,
            &crate::AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("limit")),
        )
        .expect("probe");
        work.attach(&card, Author::new("orchestrator").expect("author"), file)
            .await
            .expect("attach");
        archive(&work, &card).await;
        let stale = plan(&work).await;
        work.record_user_read(
            &card,
            &crate::ReadDevice::new("0123456789abcdef0123456789abcdef").expect("device"),
            crate::UserReadAction::Read,
            &Author::new(DEVELOPER).expect("developer"),
        )
        .await
        .expect("late read");
        let before = work.head().await.expect("head").at();
        let outcome = work.execute_archive_purge(&stale).await;
        assert!(refused(&outcome), "{outcome:?}");
        assert_eq!(work.head().await.expect("head").at(), before);
        assert!(
            ever(&work, WorkNodeKind::AttachmentCleanup)
                .await
                .is_empty(),
            "no journal row, open or closed"
        );
        assert!(
            work.pending_attachment_cleanup()
                .await
                .expect("pending")
                .is_empty()
        );

        let fresh = plan(&work).await;
        let landed = work.execute_archive_purge(&fresh).await.expect("purge");
        assert!(landed.journal_error.is_none(), "{landed:?}");
        let pending = work.pending_attachment_cleanup().await.expect("pending");
        assert_eq!(pending.len(), 1);
        let record = serde_json::to_value(&pending[0]).expect("journal");
        assert!(record["retired_at"].is_i64(), "{record}");
        assert!(path.exists(), "the graph write alone moves no bytes");
    }
}
