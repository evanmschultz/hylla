//! The person's comment and answer drafts on the board (DL-738), for the
//! desktop and, over the link, the phone and the iPad: read one, save one
//! over the version the device read, remove one once sent.
//!
//! Only the person's own surfaces call these; no agent tool does. A save
//! another device overtook comes back as
//! [`DraftSaveOutcome::Stale`](crate::drafts::DraftSaveOutcome::Stale) with
//! the draft as it is now, an answer rather than an error, so the device
//! keeps its own text and shows both.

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

/// Why the board refused a draft call, as a device reads it to say so in
/// plain words. It names the typed error that refused the call, so no
/// device reads the board's words to tell one refusal from another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftRefusalKind {
    /// A run's card: it has no board column, so the board keeps no draft
    /// for it.
    RunCard,
    /// The card or question the request names is not on the board.
    NotOnBoard,
    /// The card id names a work node that is not a card.
    NotACard,
    /// The version the device sent is no draft version.
    BadVersion,
    /// The draft could not say what it is written for, such as a question
    /// not asked on its card.
    BadDraft,
    /// A name picked could not be told apart from another.
    BadRecipient,
    /// A link in the text could not be read.
    BadLink,
    /// The text is over the limit the board takes.
    TooLong,
    /// The card is archived.
    Archived,
    /// The card or question id could not be read as an id.
    BadId,
}

/// A draft call refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum DraftApiError {
    /// An id that names no card or question, a question not on the card, or
    /// a name a reader could not tell apart: the caller's to put right.
    /// Nothing was written.
    #[error("{reason}")]
    Refused {
        /// Which refusal, for a device to say in plain words.
        kind: DraftRefusalKind,
        /// The board's own words, unchanged.
        reason: String,
    },
    /// Reading or writing `work.db` failed.
    #[error(transparent)]
    Work(WorkError),
}

impl DraftApiError {
    /// The error as every host sends it: its words, and `"draft_refused":
    /// true` with its `"refusal_kind"` when the board read the request and
    /// refused it. A device stops trying again on a refusal, which no retry
    /// can change, and says why; it branches on the fields, never on the
    /// words.
    #[must_use]
    pub fn wire_body(&self) -> serde_json::Value {
        match self {
            Self::Refused { kind, reason } => serde_json::json!({
                "error": reason,
                "draft_refused": true,
                "refusal_kind": kind,
            }),
            Self::Work(_) => serde_json::json!({ "error": self.to_string() }),
        }
    }

    fn refused(kind: DraftRefusalKind, reason: impl Into<String>) -> Self {
        Self::Refused {
            kind,
            reason: reason.into(),
        }
    }
}

/// The refusal `e` is, when the board read the request and refused it;
/// `None` for a failed read or write.
fn refusal_kind(e: &WorkError) -> Option<DraftRefusalKind> {
    Some(match e {
        WorkError::NotABoardCard { .. } => DraftRefusalKind::RunCard,
        WorkError::WrongKind {
            expected: hylla_work::WorkNodeKind::Card,
            ..
        } => DraftRefusalKind::NotACard,
        // A question id that names no question: the draft cannot say which
        // question it answers.
        WorkError::WrongKind { .. } | WorkError::BadDraft { .. } => DraftRefusalKind::BadDraft,
        WorkError::TooLong { .. } => DraftRefusalKind::TooLong,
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
        crate::parse_node_id(raw)
            .map_err(|e| DraftApiError::refused(DraftRefusalKind::BadId, format!("{raw}: {e}")))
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

/// The version a device sent. Its refusal is named here, at the one call
/// that reads a version: the board says it as any bad draft.
fn version_of(raw: &str) -> Result<hylla_work::DraftVersion, DraftApiError> {
    hylla_work::draft_version(raw).map_err(|e| match DraftApiError::from(e) {
        DraftApiError::Refused { reason, .. } => {
            DraftApiError::refused(DraftRefusalKind::BadVersion, reason)
        }
        failed @ DraftApiError::Work(_) => failed,
    })
}

fn link_in(link: LinkRequest) -> DraftLink {
    DraftLink {
        key: link.key,
        target: match link.target {
            LinkRequestTarget::Card { id } => DraftLinkTarget::Card { id },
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
            DraftLinkTarget::Card { id } => LinkRequestTarget::Card { id },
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
/// [`DraftSaveOutcome::Archived`]. A draft holds text of any length: what the
/// person writes is never cut, and their send carries no length limit, so
/// neither may the copy that keeps it safe until then.
///
/// # Errors
/// [`DraftApiError::Refused`] for a target that is no card, a question not
/// on it, or a bad name; storage failure.
pub async fn kanban_draft_save(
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
    let person = limits.without_body_limit();
    match work.draft_save(&target, content, base, &person).await {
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
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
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
        work.create_card(
            hylla_work::NewCard {
                key: "plan".into(),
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

    /// A draft far over the declared body limit saves and reads back whole:
    /// what the person writes is never cut, and their send has no limit, so
    /// the copy that keeps it until then has none either.
    #[tokio::test]
    async fn a_draft_over_the_body_limit_saves_and_reads_back_whole() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let long = "x".repeat(60_000);
        assert!(long.chars().count() > limits.body_max_chars());
        let saved = kanban_draft_save(&work, &limits, save(&card, &long, None))
            .await
            .expect("a long draft is not refused");
        assert!(matches!(saved, DraftSaveOutcome::Saved { .. }), "{saved:?}");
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
        assert_eq!(read.text.chars().count(), 60_000);
        assert_eq!(read.text, long);
    }

    /// A target that is no card, a question not on the card, or a version
    /// that is none is the caller's to put right, and writes nothing.
    #[tokio::test]
    async fn a_bad_target_is_refused() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let mut on_question = save(&card, "x", None);
        on_question.target.question_id = Some("hylla.work@main/question/none".into());
        for (request, what) in [
            (save("hylla.work@main/card/none", "x", None), "no card"),
            (on_question, "no question"),
            (save(&card, "x", Some("not-a-version")), "no version"),
        ] {
            let refused = kanban_draft_save(&work, &limits, request)
                .await
                .expect_err(what);
            assert!(
                matches!(refused, DraftApiError::Refused { .. }),
                "{what}: {refused:?}"
            );
        }
        assert!(
            work.nodes_of(hylla_work::WorkNodeKind::Draft)
                .await
                .expect("drafts")
                .is_empty()
        );
    }

    /// A run with one step's card, as a run's projection writes it: the card
    /// has no board column. Returns the run's id and the card's id.
    async fn run_card(work: &WorkGraph) -> (String, String) {
        let author = || hylla_work::Author::new("orchestrator").expect("author");
        let run = work
            .create(
                hylla_work::NewWorkNode {
                    kind: hylla_work::WorkNodeKind::Run,
                    key: "drafts-run".into(),
                    author: author(),
                    body: "drafts".into(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("run");
        let step = work
            .create(
                hylla_work::NewWorkNode {
                    kind: hylla_work::WorkNodeKind::Card,
                    key: "drafts-run:refusal-step".into(),
                    author: author(),
                    body: "running".into(),
                    to: Vec::new(),
                },
                &[(hylla_work::WorkEdgeKind::StepOf, run.id.clone())],
            )
            .await
            .expect("run's card");
        (run.id.to_string(), step.id.to_string())
    }

    /// Every refusal names its kind on the wire, beside `"draft_refused"`, so
    /// a device says it in plain words and keeps the board's words only for
    /// the person who asks. Each kind comes from the typed error that refused
    /// the call. A failed read or write names no kind.
    #[tokio::test]
    async fn every_draft_refusal_names_its_kind_on_the_wire() {
        let work = work().await;
        let limits = limits();
        let card = card(&work).await;
        let (run, step) = run_card(&work).await;
        let other = work
            .create_card(
                hylla_work::NewCard {
                    key: "other".into(),
                    author: hylla_work::Author::new("planner").expect("author"),
                    title: "Other".into(),
                    column: "todo".into(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &hylla_work::DeclaredColumns::new(["todo"]).expect("columns"),
            )
            .await
            .expect("other card");
        let elsewhere = work
            .create_entry(
                hylla_work::NewWorkNode {
                    kind: hylla_work::WorkNodeKind::Question,
                    key: "asked-elsewhere".into(),
                    author: hylla_work::Author::new("orchestrator").expect("author"),
                    body: "Ship it?".into(),
                    to: vec!["developer".into()],
                },
                &[(hylla_work::WorkEdgeKind::On, other.id.clone())],
                hylla_work::EntryMeta::default(),
            )
            .await
            .expect("question");

        let mut not_asked_here = save(&card, "x", None);
        not_asked_here.target.question_id = Some(elsewhere.id.to_string());
        let mut unclear_name = save(&card, "x", None);
        unclear_name.to = vec![String::new()];
        let mut twice_linked = save(&card, "x", None);
        twice_linked.links.push(twice_linked.links[0].clone());

        let mut refusals: Vec<(&str, DraftApiError)> = Vec::new();
        for (kind, request) in [
            ("not_on_board", save("hylla.work@main/card/none", "x", None)),
            ("not_a_card", save(&run, "x", None)),
            ("run_card", save(&step, "x", None)),
            ("bad_version", save(&card, "x", Some("not-a-version"))),
            ("bad_draft", not_asked_here),
            ("bad_recipient", unclear_name),
            ("bad_link", twice_linked),
        ] {
            let refused = kanban_draft_save(&work, &limits, request)
                .await
                .expect_err(kind);
            refusals.push((kind, refused));
        }
        let clear = kanban_draft_clear(
            &work,
            &DraftClearRequest {
                target: DraftTargetRequest {
                    card_id: card.clone(),
                    question_id: None,
                },
                base: "not-a-version".into(),
            },
        )
        .await
        .expect_err("a removal of no version");
        refusals.push(("bad_version", clear));

        for (kind, refused) in &refusals {
            let wire = refused.wire_body();
            assert_eq!(
                wire["draft_refused"],
                serde_json::json!(true),
                "{kind}: {wire}"
            );
            assert_eq!(
                wire["refusal_kind"],
                serde_json::json!(kind),
                "{kind}: {wire}"
            );
            assert!(
                wire["error"].as_str().is_some_and(|e| !e.is_empty()),
                "the board's own words stay on request: {wire}"
            );
        }
        // The board's own words cross unchanged beside the kind.
        let words = |kind: &str| {
            refusals
                .iter()
                .find(|(k, _)| *k == kind)
                .map(|(_, e)| e.wire_body()["error"].as_str().unwrap_or("").to_owned())
                .expect(kind)
        };
        assert!(
            words("not_on_board").contains("is not on the board"),
            "{}",
            words("not_on_board")
        );
        assert!(
            words("run_card").contains("carries no board column"),
            "{}",
            words("run_card")
        );
        assert!(
            words("run_card").contains(&step),
            "the run's card is named: {}",
            words("run_card")
        );

        let failed = DraftApiError::Work(WorkError::Clock {
            reason: "no clock".to_owned(),
        })
        .wire_body();
        assert!(failed.get("refusal_kind").is_none(), "{failed}");
        assert!(failed.get("draft_refused").is_none(), "{failed}");
    }
}
