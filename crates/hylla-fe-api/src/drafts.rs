//! The person's comment and answer drafts on the board, for the
//! desktop and, over the link, the phone and the iPad: read one, save one
//! over the version the device read, remove one once sent.
//!
//! Only the person's own surfaces call these; no agent tool does, so a draft
//! is never refused for its size. A save another device overtook comes back
//! as [`DraftSaveOutcome::Stale`](crate::drafts::DraftSaveOutcome::Stale)
//! with the draft as it is now, an answer rather than an error, so the device
//! keeps its own text and shows both. A save the board refuses comes back as
//! [`DraftSaveOutcome::Refused`](crate::drafts::DraftSaveOutcome::Refused)
//! with its reason, an answer too, so the device keeps the text and stops
//! trying: no retry changes a refusal. Only a failed read or write is an
//! error, which a device tries again.

use hylla_work::{
    Draft, DraftError, DraftLines, DraftLink, DraftLinkTarget, DraftTarget, DraftText, WorkError,
    WorkGraph, WorkLimits,
};
use serde::{Deserialize, Serialize};

use crate::dto::{LinkLines, LinkRequest, LinkRequestTarget};

/// Which draft: the comment on a card, or the answer to one of its questions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftTargetRequest {
    /// Work-graph id of the card.
    pub card_id: String,
    /// Work-graph id of the question the answer answers; absent for a
    /// comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
}

/// The person saves what they have written so far.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftSaveRequest {
    /// Which draft.
    #[serde(flatten)]
    pub target: DraftTargetRequest,
    /// The text, as typed.
    pub text: String,
    /// Whom they picked so far; may be no one.
    #[serde(default)]
    pub to: Vec<String>,
    /// The links picked into the text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRequest>,
    /// The version this device last read or saved; absent when it holds
    /// none. A save over a version another device wrote since is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

/// The person's draft was sent or thrown away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftClearRequest {
    /// Which draft.
    #[serde(flatten)]
    pub target: DraftTargetRequest,
    /// The version this device last read or saved: a newer one another
    /// device saved is kept.
    pub base: String,
}

/// One draft as the person's devices read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KanbanDraft {
    /// Work-graph id of the card.
    pub card_id: String,
    /// The question an answer draft answers; absent for a comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    /// The text, as typed.
    pub text: String,
    /// Whom they picked; may be no one.
    pub to: Vec<String>,
    /// The links picked into the text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRequest>,
    /// This version: the next save names it.
    pub version: String,
    /// When it was saved, RFC 3339 in UTC.
    pub at: String,
}

/// What a save did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum DraftSaveOutcome {
    /// Saved; this is the draft now.
    Saved {
        /// The draft as saved.
        draft: KanbanDraft,
    },
    /// Another device saved or removed the draft since this one read it.
    /// Nothing was written; this device keeps its text.
    Stale {
        /// The draft as it is now; absent once it was removed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<KanbanDraft>,
    },
    /// The card was deleted, and its drafts with it. Nothing was written,
    /// and no later save can land: the device stops trying and keeps its
    /// text.
    Gone,
    /// The card is archived. Nothing was written until the person
    /// unarchives it; the device keeps its text and shows `message`.
    Archived {
        /// What the person reads.
        message: String,
    },
    /// The board read the save and refused it. Nothing was written, and the
    /// same save is refused again: the device stops trying, keeps its text
    /// and shows `message`.
    Refused {
        /// Which refusal, for a device to branch on.
        kind: DraftRefusalKind,
        /// What the person reads.
        message: String,
    },
}

/// Why the board refused a draft call. It names the typed error that refused
/// it, so no device reads the board's words to tell one from another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftRefusalKind {
    /// A run's card: it has no board column, so the board keeps no draft
    /// for it.
    RunCard,
    /// The card or question id the request names is none on the board, and
    /// the card was never deleted.
    NotOnBoard,
    /// The card id names a work node that is not a card.
    NotACard,
    /// The version the device sent is no draft version.
    BadVersion,
    /// The draft does not fit its card, such as a question not asked on it.
    BadDraft,
    /// A name picked could not be told apart from another.
    BadRecipient,
    /// A link in the text could not be kept.
    BadLink,
    /// The card is archived. A save says so as
    /// [`DraftSaveOutcome::Archived`]; only a removal could name this kind.
    Archived,
}

impl DraftRefusalKind {
    /// What the person reads for this refusal.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::RunCard => {
                "This card belongs to a workflow run, so the board keeps no draft for it. Your text is kept here."
            }
            Self::NotOnBoard => {
                "This card or question is not on the board, so the draft was not saved. Your text is kept here."
            }
            Self::NotACard => {
                "This is not a board card, so the draft was not saved. Your text is kept here."
            }
            Self::BadVersion => {
                "The draft's version could not be read, so it was not saved. Your text is kept here."
            }
            Self::BadDraft => {
                "This draft does not answer a question on this card, so it was not saved. Your text is kept here."
            }
            Self::BadRecipient => {
                "A name picked for this draft is not clear, so it was not saved. Your text is kept here."
            }
            Self::BadLink => {
                "A link in this draft could not be kept, so it was not saved. Your text is kept here."
            }
            Self::Archived => "This card is archived. Unarchive it to keep writing.",
        }
    }
}

/// What a removal did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum DraftClearOutcome {
    /// Gone, or gone already.
    Cleared,
    /// Another device saved newer text since, which stays.
    Stale {
        /// The draft as it is now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<KanbanDraft>,
    },
}

/// A draft call refused or failed. A save answers a refusal as
/// [`DraftSaveOutcome::Refused`] instead; a read or a removal returns it.
#[derive(Debug, thiserror::Error)]
pub enum DraftApiError {
    /// An id that names no card or question, a question not on the card, or
    /// a name a reader could not tell apart: the caller's to put right.
    /// Nothing was written.
    #[error("{reason}")]
    Refused {
        /// Which refusal.
        kind: DraftRefusalKind,
        /// The board's own words.
        reason: String,
    },
    /// Reading or writing `work.db` failed.
    #[error(transparent)]
    Work(WorkError),
}

impl DraftApiError {
    fn refused(kind: DraftRefusalKind, reason: impl Into<String>) -> Self {
        Self::Refused {
            kind,
            reason: reason.into(),
        }
    }
}

/// The refusal `e` is, when the board read the request and refused it;
/// `None` for a read or write that failed, or a row it could not read.
fn refusal_kind(e: &WorkError) -> Option<DraftRefusalKind> {
    use hylla_work::WorkNodeKind;
    Some(match e {
        WorkError::NotABoardCard { .. } => DraftRefusalKind::RunCard,
        WorkError::WrongKind {
            expected: WorkNodeKind::Card,
            ..
        } => DraftRefusalKind::NotACard,
        // A question id that names no question, or a question not asked on
        // the card: the draft cannot say what it answers.
        WorkError::WrongKind {
            expected: WorkNodeKind::Question,
            ..
        }
        | WorkError::BadDraft { .. } => DraftRefusalKind::BadDraft,
        WorkError::BadRecipient { .. } => DraftRefusalKind::BadRecipient,
        WorkError::Link(_) => DraftRefusalKind::BadLink,
        WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. }) => {
            DraftRefusalKind::NotOnBoard
        }
        _ => return None,
    })
}

impl From<WorkError> for DraftApiError {
    fn from(e: WorkError) -> Self {
        let Some(kind) = refusal_kind(&e) else {
            return Self::Work(e);
        };
        let reason = match e {
            WorkError::Storage(hylla_storage::StorageError::NodeNotFound { id, .. }) => {
                format!("{id} is not on the board")
            }
            other => other.to_string(),
        };
        Self::refused(kind, reason)
    }
}

fn target_of(request: &DraftTargetRequest) -> Result<DraftTarget, DraftApiError> {
    let id = |raw: &str| {
        crate::parse_node_id(raw).map_err(|e| {
            DraftApiError::refused(DraftRefusalKind::NotOnBoard, format!("{raw}: {e}"))
        })
    };
    let card = id(&request.card_id)?;
    Ok(match &request.question_id {
        None => DraftTarget::Comment { card },
        Some(question) => DraftTarget::Answer {
            card,
            question: id(question)?,
        },
    })
}

/// The version a device sent. The board says a bad one as any bad draft, so
/// its refusal is named here, at the one call that reads a version.
fn version_of(raw: &str) -> Result<hylla_work::DraftVersion, DraftApiError> {
    hylla_work::draft_version(raw)
        .map_err(|e| DraftApiError::refused(DraftRefusalKind::BadVersion, e.to_string()))
}

fn link_in(link: LinkRequest) -> DraftLink {
    DraftLink {
        key: link.key,
        target: match link.target {
            LinkRequestTarget::Card { id, title: _ } => DraftLinkTarget::Card { id },
            LinkRequestTarget::Comment { id } => DraftLinkTarget::Comment { id },
            LinkRequestTarget::File {
                path,
                lines,
                branch,
            } => DraftLinkTarget::File {
                path,
                lines: lines.map(|l| DraftLines {
                    start: l.start,
                    end: l.end,
                }),
                branch,
            },
            LinkRequestTarget::Person { name, id } => DraftLinkTarget::Person { name, id },
        },
    }
}

fn link_out(link: DraftLink) -> LinkRequest {
    LinkRequest {
        key: link.key,
        target: match link.target {
            DraftLinkTarget::Card { id } => LinkRequestTarget::Card { id, title: None },
            DraftLinkTarget::Comment { id } => LinkRequestTarget::Comment { id },
            DraftLinkTarget::File {
                path,
                lines,
                branch,
            } => LinkRequestTarget::File {
                path,
                lines: lines.map(|l| LinkLines {
                    start: l.start,
                    end: l.end,
                }),
                branch,
            },
            DraftLinkTarget::Person { name, id } => LinkRequestTarget::Person { name, id },
        },
    }
}

fn shown(draft: Draft) -> KanbanDraft {
    KanbanDraft {
        card_id: draft.target.card().as_str().to_owned(),
        question_id: draft.target.question().map(|q| q.as_str().to_owned()),
        text: draft.content.text,
        to: draft.content.to,
        links: draft.content.links.into_iter().map(link_out).collect(),
        version: draft.version.to_string(),
        at: draft.at,
    }
}

/// The person's draft the request names, or `None` when there is none.
///
/// # Errors
/// [`DraftApiError::Refused`] for an id that is none; storage failure.
pub async fn kanban_draft_get(
    work: &WorkGraph,
    request: &DraftTargetRequest,
) -> Result<Option<KanbanDraft>, DraftApiError> {
    Ok(work.draft(&target_of(request)?).await?.map(shown))
}

/// Saves the person's draft over the version the device read; a card
/// deleted since is answered [`DraftSaveOutcome::Gone`], an archived one
/// [`DraftSaveOutcome::Archived`], and a save the board refuses
/// [`DraftSaveOutcome::Refused`] with its kind. `limits` never bound the
/// text: it is the person's own.
///
/// # Errors
/// [`DraftApiError::Work`] when reading or writing `work.db` failed, or a
/// row could not be read; a device tries that again.
pub async fn kanban_draft_save(
    work: &WorkGraph,
    limits: &WorkLimits,
    request: DraftSaveRequest,
) -> Result<DraftSaveOutcome, DraftApiError> {
    match save(work, &limits.without_text_limits(), request).await {
        Err(DraftApiError::Refused { kind, .. }) => Ok(DraftSaveOutcome::Refused {
            kind,
            message: kind.message().to_owned(),
        }),
        answered => answered,
    }
}

/// [`kanban_draft_save`] with a refusal still an error.
async fn save(
    work: &WorkGraph,
    limits: &WorkLimits,
    request: DraftSaveRequest,
) -> Result<DraftSaveOutcome, DraftApiError> {
    let target = target_of(&request.target)?;
    let base = request.base.as_deref().map(version_of).transpose()?;
    let content = DraftText {
        text: request.text,
        to: request.to,
        links: request.links.into_iter().map(link_in).collect(),
    };
    match work.draft_save(&target, content, base, limits).await {
        Ok(draft) => Ok(DraftSaveOutcome::Saved {
            draft: shown(draft),
        }),
        Err(DraftError::Stale { current }) => Ok(DraftSaveOutcome::Stale {
            current: current.map(|d| shown(*d)),
        }),
        Err(DraftError::Gone) => Ok(DraftSaveOutcome::Gone),
        Err(archived @ DraftError::Archived) => Ok(DraftSaveOutcome::Archived {
            message: archived.to_string(),
        }),
        Err(DraftError::Work(e)) => Err(e.into()),
    }
}

/// Removes the person's draft, as the device last read it.
///
/// # Errors
/// [`DraftApiError::Refused`] for an id or version that is none; storage
/// failure.
pub async fn kanban_draft_clear(
    work: &WorkGraph,
    request: &DraftClearRequest,
) -> Result<DraftClearOutcome, DraftApiError> {
    let target = target_of(&request.target)?;
    match work.draft_clear(&target, version_of(&request.base)?).await {
        Ok(()) => Ok(DraftClearOutcome::Cleared),
        Err(DraftError::Stale { current }) => Ok(DraftClearOutcome::Stale {
            current: current.map(|d| shown(*d)),
        }),
        // A card deleted took its drafts with it: nothing is left to remove.
        Err(DraftError::Gone) => Ok(DraftClearOutcome::Cleared),
        // A removal never loses words, so no archive refuses one; said
        // whole should one ever come.
        Err(archived @ DraftError::Archived) => Err(DraftApiError::refused(
            DraftRefusalKind::Archived,
            archived.to_string(),
        )),
        Err(DraftError::Work(e)) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn work() -> WorkGraph {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
            hylla_storage_sqlite::StoreRole::Work,
        )
        .await
        .expect("open");
        WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema")
    }

    fn limits() -> WorkLimits {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                .expect("limits definition"),
        );
        WorkLimits::resolve(&cascade).expect("limits")
    }

    async fn card(work: &WorkGraph) -> String {
        card_keyed(work, "plan").await
    }

    async fn card_keyed(work: &WorkGraph, key: &str) -> String {
        work.create_card(
            hylla_work::NewCard {
                key: key.into(),
                author: hylla_work::Author::new("planner").expect("author"),
                title: "Plan".into(),
                column: "todo".into(),
                body: String::new(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("card")
        .id
        .to_string()
    }

    /// A `kind` node keyed `key`, with `edges` out of it.
    async fn node(
        work: &WorkGraph,
        kind: hylla_work::WorkNodeKind,
        key: &str,
        edges: &[(hylla_work::WorkEdgeKind, hylla_model::NodeId)],
    ) -> hylla_model::NodeId {
        let new = hylla_work::NewWorkNode {
            kind,
            key: key.into(),
            author: hylla_work::Author::new("planner").expect("author"),
            body: "a remark".into(),
            to: Vec::new(),
        };
        work.create(new, edges).await.expect("node").id
    }

    fn save(card: &str, text: &str, base: Option<&str>) -> DraftSaveRequest {
        DraftSaveRequest {
            target: DraftTargetRequest {
                card_id: card.to_owned(),
                question_id: None,
            },
            text: text.to_owned(),
            to: Vec::new(),
            links: vec![LinkRequest {
                key: "f".into(),
                target: LinkRequestTarget::File {
                    path: "/abs/notes.md".into(),
                    lines: Some(LinkLines { start: 2, end: 4 }),
                    branch: None,
                },
            }],
            base: base.map(str::to_owned),
        }
    }

    /// Saved with no one picked and read back whole, links included; a save
    /// over a version another device replaced is answered stale with that
    /// device's draft, on the wire as the devices read it.
    #[tokio::test]
    async fn a_stale_save_is_answered_with_the_draft_as_it_is_now() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let DraftSaveOutcome::Saved { draft: first } =
            kanban_draft_save(&work, &limits, save(&card, "first", None))
                .await
                .expect("saved")
        else {
            panic!("not saved");
        };
        assert!(first.to.is_empty());
        let read = kanban_draft_get(
            &work,
            &DraftTargetRequest {
                card_id: card.clone(),
                question_id: None,
            },
        )
        .await
        .expect("read")
        .expect("kept");
        assert_eq!(read, first);
        assert_eq!(read.links, save(&card, "", None).links);
        kanban_draft_save(
            &work,
            &limits,
            save(&card, "the Mac's", Some(&first.version)),
        )
        .await
        .expect("saved over the first");
        let stale = kanban_draft_save(
            &work,
            &limits,
            save(&card, "the phone's", Some(&first.version)),
        )
        .await
        .expect("answered");
        let wire = serde_json::to_value(&stale).expect("wire");
        assert_eq!(wire["outcome"], "stale", "{wire}");
        assert_eq!(wire["current"]["text"], "the Mac's", "{wire}");
        let cleared = kanban_draft_clear(
            &work,
            &DraftClearRequest {
                target: DraftTargetRequest {
                    card_id: card.clone(),
                    question_id: None,
                },
                base: first.version.clone(),
            },
        )
        .await
        .expect("answered");
        assert!(
            matches!(&cleared, DraftClearOutcome::Stale { current: Some(c) } if c.text == "the Mac's"),
            "{cleared:?}"
        );
    }

    /// A save for a card deleted since is answered `gone`, so the device
    /// stops trying and says so; removing its draft then is passed over.
    #[tokio::test]
    async fn a_save_on_a_deleted_card_is_answered_gone() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let DraftSaveOutcome::Saved { draft: first } =
            kanban_draft_save(&work, &limits, save(&card, "first", None))
                .await
                .expect("saved")
        else {
            panic!("not saved");
        };
        let id = crate::parse_node_id(&card).expect("id");
        let node = work.node(&id).await.expect("read card");
        work.delete_card(&node).await.expect("deleted");
        for base in [Some(first.version.as_str()), None] {
            let gone = kanban_draft_save(&work, &limits, save(&card, "more", base))
                .await
                .expect("answered");
            let wire = serde_json::to_value(&gone).expect("wire");
            assert_eq!(wire, serde_json::json!({"outcome": "gone"}), "{base:?}");
        }
        let cleared = kanban_draft_clear(
            &work,
            &DraftClearRequest {
                target: DraftTargetRequest {
                    card_id: card.clone(),
                    question_id: None,
                },
                base: first.version,
            },
        )
        .await
        .expect("answered");
        assert_eq!(cleared, DraftClearOutcome::Cleared);
    }

    /// A save for an archived card is answered `archived` with the words the
    /// person reads, and writes nothing; once unarchived, it saves.
    #[tokio::test]
    async fn a_save_on_an_archived_card_is_answered_archived() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let id = crate::parse_node_id(&card).expect("id");
        let node = work.node(&id).await.expect("read card");
        let archived = work
            .archive_card(&node, hylla_work::Author::new("developer").expect("author"))
            .await
            .expect("archived");
        let refused = kanban_draft_save(&work, &limits, save(&card, "kept here", None))
            .await
            .expect("answered");
        let wire = serde_json::to_value(&refused).expect("wire");
        assert_eq!(
            wire,
            serde_json::json!({
                "outcome": "archived",
                "message": "This card is archived. Unarchive it to keep writing.",
            }),
        );
        let target = DraftTargetRequest {
            card_id: card.clone(),
            question_id: None,
        };
        assert_eq!(kanban_draft_get(&work, &target).await.expect("read"), None);
        work.unarchive_card(
            &archived,
            hylla_work::Author::new("developer").expect("author"),
        )
        .await
        .expect("unarchived");
        let saved = kanban_draft_save(&work, &limits, save(&card, "kept here", None))
            .await
            .expect("answered");
        assert!(matches!(saved, DraftSaveOutcome::Saved { .. }), "{saved:?}");
    }

    /// The person's 60,000-character draft, three times the shipped body
    /// limit and full of text the wire escapes, is saved and reads back byte
    /// for byte. Catches a draft sized by the limits an agent's words keep.
    #[tokio::test]
    async fn the_persons_long_draft_is_saved_and_read_back_whole() {
        let work = work().await;
        let card = card(&work).await;
        let text = "é\"\n".repeat(20_000);
        assert_eq!(text.chars().count(), 60_000);
        let saved = kanban_draft_save(&work, &limits(), save(&card, &text, None))
            .await
            .expect("answered");
        assert!(matches!(saved, DraftSaveOutcome::Saved { .. }), "{saved:?}");
        let read = kanban_draft_get(
            &work,
            &DraftTargetRequest {
                card_id: card,
                question_id: None,
            },
        )
        .await
        .expect("read")
        .expect("kept");
        assert_eq!(read.text, text, "read back whole");
    }

    /// Each save the board refuses is answered `refused` with its kind and
    /// the words the person reads, on the wire as the devices read it, and
    /// writes nothing: no card, no question, a comment's id, a bad version,
    /// an id that is none, a name no reader could tell apart, a link key
    /// given twice, a run's card and a question asked on another card.
    /// Catches a refusal sent as an error, which a device retries for ever
    /// as an unreached board.
    #[tokio::test]
    async fn a_refused_save_is_answered_with_its_kind() {
        use hylla_work::{WorkEdgeKind, WorkNodeKind};

        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let card_id = crate::parse_node_id(&card).expect("id");
        let on = |id| [(WorkEdgeKind::On, id)];
        let comment = node(&work, WorkNodeKind::Comment, "said", &on(card_id)).await;
        let run = node(&work, WorkNodeKind::Run, "run", &[]).await;
        let step = [(WorkEdgeKind::StepOf, run)];
        let run_card = node(&work, WorkNodeKind::Card, "run:step%3A0", &step).await;
        let other = card_keyed(&work, "other").await;
        let other = crate::parse_node_id(&other).expect("id");
        let elsewhere = node(&work, WorkNodeKind::Question, "q", &on(other)).await;
        let mut on_question = save(&card, "x", None);
        on_question.target.question_id = Some("hylla.work@main/question/none".into());
        let mut on_another_cards_question = save(&card, "x", None);
        on_another_cards_question.target.question_id = Some(elsewhere.as_str().to_owned());
        let mut unclear_name = save(&card, "x", None);
        unclear_name.to = vec![String::new()];
        let mut twice_linked = save(&card, "x", None);
        twice_linked.links.push(twice_linked.links[0].clone());
        for (request, kind) in [
            (save("hylla.work@main/card/none", "x", None), "not_on_board"),
            (on_question, "not_on_board"),
            (save(comment.as_str(), "x", None), "not_a_card"),
            (save(&card, "x", Some("not-a-version")), "bad_version"),
            (save("not an id", "x", None), "not_on_board"),
            (unclear_name, "bad_recipient"),
            (twice_linked, "bad_link"),
            (save(run_card.as_str(), "x", None), "run_card"),
            (on_another_cards_question, "bad_draft"),
        ] {
            let refused = kanban_draft_save(&work, &limits, request)
                .await
                .unwrap_or_else(|e| panic!("{kind}: answered, not failed: {e:?}"));
            let wire = serde_json::to_value(&refused).expect("wire");
            assert_eq!(wire["outcome"], "refused", "{kind}: {wire}");
            assert_eq!(wire["kind"], kind, "{kind}: {wire}");
            let message = wire["message"].as_str().unwrap_or_default();
            assert!(message.ends_with("Your text is kept here."), "{wire}");
        }
        assert!(
            work.nodes_of(hylla_work::WorkNodeKind::Draft)
                .await
                .expect("drafts")
                .is_empty()
        );
    }

    /// A card row the board cannot read is still an error, never a refusal,
    /// so a device tries again rather than giving up on a board that could
    /// not answer. Catches a mapping that turns every failure into `refused`.
    #[tokio::test]
    async fn a_row_the_board_cannot_read_is_still_an_error() {
        use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};

        let work = work().await;
        let card = card(&work).await;
        let id = crate::parse_node_id(&card).expect("id");
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
        let mut row = work.storage().get_node(&scope, &id).await.expect("row");
        let high = work.high_water().await.expect("mark").value();
        row.core.content = Some("not a work payload".into());
        row.version = SnapshotWindow::open(Snapshot::new(high + Snapshot::SCALE));
        work.storage()
            .apply(ChangeSet {
                scope,
                nodes: vec![row],
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            })
            .await
            .expect("an unreadable card row");
        let failed = kanban_draft_save(&work, &limits(), save(&card, "x", None)).await;
        assert!(
            matches!(failed, Err(DraftApiError::Work(_))),
            "a failure stays an error: {failed:?}"
        );
    }

    /// A store failure that is no missing row, as a driver's I/O error, maps
    /// to an error, never a refusal, so a device tries it again. Checked at
    /// the mapping: no test here makes the store itself fail. Catches every
    /// storage failure read as `not_on_board`.
    #[test]
    fn a_storage_failure_is_an_error_not_a_refusal() {
        let io = hylla_storage::StorageError::Backend(Box::new(std::io::Error::other("disk I/O")));
        let failed = DraftApiError::from(WorkError::Storage(io));
        assert!(matches!(failed, DraftApiError::Work(_)), "{failed:?}");
    }
}
