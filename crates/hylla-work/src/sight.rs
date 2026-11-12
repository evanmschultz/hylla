//! The one access check every link passes (DL-691 item 3): what the picker
//! offers, what a write resolves, and what a read shows of a link's target
//! are each decided here, keyed on who reads, before the target is read.
//!
//! The board has one level today. The person sees every card; an agent sees
//! every card outside the person's private columns (DL-574 item 3). When
//! levels come, they change [`Sight::sees_place`] and nothing else: no
//! picker, resolver or render path holds a visibility rule of its own.

use std::collections::BTreeSet;

use hylla_model::{NodeId, Snapshot};
use hylla_storage::StorageError;

use crate::board::BoardColumns;
use crate::head::WorkHead;
use crate::settings_request::DecisionsAhead;
use crate::{WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind};

/// Who reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// The board's person.
    Person,
    /// An agent: the orchestrator or a session on a card.
    Agent,
}

/// Where a link's target lives, as far as seeing it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place<'a> {
    /// On a card in `column`, or on no column: the card itself, an entry in
    /// its thread, or a file attached to either.
    Card {
        /// The card's column, as the read sees it.
        column: Option<&'a str>,
    },
    /// On a card no longer on the board, which last stood in `column`. Its key
    /// still names it, and only a column declared now can say what that column
    /// is: a name since removed may have been private.
    GoneCard {
        /// The column of the card's last stored version.
        column: Option<&'a str>,
    },
    /// A person or agent, by board identity.
    Person,
    /// A file in the open project, before it is attached: once linked it is
    /// a file on the card the link is written on. A file in an attachments
    /// folder is a project file like any other.
    ProjectFile,
}

/// A link's target, by id where it has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject<'a> {
    /// A card.
    Card(&'a NodeId),
    /// A comment, question, answer or outcome.
    Entry(&'a NodeId),
    /// A file attached to a card or an entry.
    Attachment(&'a NodeId),
    /// A person or agent.
    Person,
    /// A file in the open project, as in [`Place::ProjectFile`].
    ProjectFile,
}

/// What one reader may see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sight {
    reader: Reader,
    private: BTreeSet<String>,
    /// Every column the board declares, when this sight was read from them.
    declared: Option<BTreeSet<String>>,
}

impl Sight {
    /// What `reader` sees, given the columns whose cards are the person's
    /// alone, and with no list of the board's columns to go by: so a gone card is
    /// judged by these names alone, with no way to tell a column since removed.
    #[must_use]
    pub fn new(reader: Reader, private: BTreeSet<String>) -> Self {
        Self {
            reader,
            private,
            declared: None,
        }
    }

    /// What the board's person sees, for a read that is theirs. The person
    /// sees every card whatever its column, so no columns are asked for.
    #[must_use]
    pub fn person() -> Self {
        Self::new(Reader::Person, BTreeSet::new())
    }

    /// What `reader` sees on a board declaring `columns`.
    #[must_use]
    pub fn of(reader: Reader, columns: &BoardColumns) -> Self {
        Self {
            reader,
            private: columns.private(),
            declared: Some(columns.list().iter().map(|c| c.name.clone()).collect()),
        }
    }

    /// What every reader of text written on a card in `column` sees: the
    /// least any of them sees. A private card's text is the person's alone;
    /// any other is read by agents too, so a link in it offers only what an
    /// agent sees, and no private title lands where an agent reads it.
    #[must_use]
    pub fn of_text_in(column: Option<&str>, columns: &BoardColumns) -> Self {
        let reader = if column.is_some_and(|c| columns.is_private(c)) {
            Reader::Person
        } else {
            Reader::Agent
        };
        Self::of(reader, columns)
    }

    /// Who reads.
    #[must_use]
    pub fn reader(&self) -> Reader {
        self.reader
    }

    /// Whether the reader sees what lives at `place`. Every other answer
    /// here comes from this one.
    #[must_use]
    pub fn sees_place(&self, place: Place<'_>) -> bool {
        match (self.reader, place) {
            (Reader::Person, _) | (Reader::Agent, Place::Person | Place::ProjectFile) => true,
            (Reader::Agent, Place::Card { column }) => {
                !column.is_some_and(|c| self.private.contains(c))
            }
            (Reader::Agent, Place::GoneCard { column }) => column.is_some_and(|c| {
                !self.private.contains(c)
                    && self.declared.as_ref().is_none_or(|all| all.contains(c))
            }),
        }
    }

    /// Whether the reader sees `subject` in `head`, its card's column as
    /// `ahead`'s pending decisions leave it. Only where the target lives is
    /// read: its card and that card's column. A card no longer on the board has
    /// no column to read here; the queue, which names ids, does not trust this
    /// answer for one.
    ///
    /// # Errors
    /// A malformed row, or an edge of a kind the work graph does not write.
    pub fn sees(
        &self,
        head: &WorkHead,
        ahead: Option<&DecisionsAhead>,
        subject: Subject<'_>,
    ) -> Result<bool, WorkError> {
        let card = match subject {
            Subject::Person => return Ok(self.sees_place(Place::Person)),
            Subject::ProjectFile => return Ok(self.sees_place(Place::ProjectFile)),
            Subject::Card(id) => Some(id.clone()),
            Subject::Entry(id) => card_of_entry(head, id)?,
            Subject::Attachment(id) => card_of_attachment(head, id)?,
        };
        let Some(card) = card else {
            return Ok(self.sees_place(Place::Card { column: None }));
        };
        let column = match head.column_of(&card) {
            Ok(column) => column,
            Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => None,
            Err(other) => return Err(other),
        };
        let column = match ahead {
            Some(ahead) => ahead.column_of(&card, column.as_deref()).map(str::to_owned),
            None => column,
        };
        Ok(self.sees_place(Place::Card {
            column: column.as_deref(),
        }))
    }

    /// Whether the reader sees the stored node `id` at the pin `at`, its card's
    /// column as `ahead`'s pending decisions leave it. This asks the store for
    /// the one card that matters, so a write route checks an id it was given
    /// without reading the board. A person's draft has no card to read: it is
    /// theirs alone wherever it was written for. A column's order row hangs on no
    /// card either, and its id names its column, so a private column's row is as
    /// private as the cards it lists.
    ///
    /// Named limit: any other row on no card (a notice, a run, a branch, a column's
    /// own row, a public column's order row) counts as seen, so a route naming one
    /// says it exists and what kind it is. Such a row is no one's card.
    ///
    /// # Errors
    /// A malformed card row, or storage failure.
    pub async fn sees_stored(
        &self,
        work: &WorkGraph,
        ahead: &DecisionsAhead,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<bool, WorkError> {
        if WorkNodeKind::of_id(id) == Some(WorkNodeKind::Draft) {
            return Ok(self.reader == Reader::Person);
        }
        if WorkNodeKind::of_id(id) == Some(WorkNodeKind::Order) {
            let column = self.private.iter().find(|column| {
                work.id_for(WorkNodeKind::Order, &crate::order_key(column))
                    .is_ok_and(|order| order == *id)
            });
            return Ok(self.sees_place(Place::Card {
                column: column.map(String::as_str),
            }));
        }
        let Some(card) = work.holding_card_at(id, at).await? else {
            return Ok(self.sees_place(Place::Card { column: None }));
        };
        let column = work.card_at(&card, at).await?.and_then(|row| row.column);
        Ok(self.sees_place(Place::Card {
            column: ahead.column_of(&card, column.as_deref()),
        }))
    }
}

/// The part of the board [`Sight::sees`] reads for a few subjects, and the
/// subjects it was read for. It answers only for those: a subject it was not
/// read for may need a row it lacks, and a missing row would read as "seen".
#[derive(Clone)]
pub struct SightHead {
    head: WorkHead,
    cards: BTreeSet<NodeId>,
    entries: BTreeSet<NodeId>,
    attachments: BTreeSet<NodeId>,
}

impl SightHead {
    /// Whether this view was read for `subject`. A person and a project file
    /// need no row, so every view holds them.
    #[must_use]
    pub fn covers(&self, subject: Subject<'_>) -> bool {
        match subject {
            Subject::Person | Subject::ProjectFile => true,
            Subject::Card(id) => self.cards.contains(id),
            Subject::Entry(id) => self.entries.contains(id),
            Subject::Attachment(id) => self.attachments.contains(id),
        }
    }
}

impl Sight {
    /// [`sees`](Self::sees) on a view read for a few subjects.
    ///
    /// # Errors
    /// [`WorkError::NotInSightView`] for a subject `view` was not read for, and
    /// as [`sees`](Self::sees).
    pub fn sees_in(
        &self,
        view: &SightHead,
        ahead: Option<&DecisionsAhead>,
        subject: Subject<'_>,
    ) -> Result<bool, WorkError> {
        match subject {
            Subject::Card(id) | Subject::Entry(id) | Subject::Attachment(id)
                if !view.covers(subject) =>
            {
                Err(WorkError::NotInSightView { id: id.clone() })
            }
            _ => self.sees(&view.head, ahead, subject),
        }
    }
}

impl WorkGraph {
    /// The rows [`Sight::sees`] reads for these `subjects` at the pin `at`, and
    /// no other: each entry's and attachment's edges, each attachment's target
    /// with its row and its edges, those of the question an answer answers, and
    /// each card reached or named with its row and its edges. A write that links
    /// a few targets checks them on this, never on the board.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn sight_head_at(
        &self,
        subjects: &[Subject<'_>],
        at: Snapshot,
    ) -> Result<SightHead, WorkError> {
        use futures::TryStreamExt;

        let (mut cards, mut entries, mut attachments) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for subject in subjects {
            match *subject {
                Subject::Card(id) => cards.insert(id.clone()),
                Subject::Entry(id) => entries.insert(id.clone()),
                Subject::Attachment(id) => attachments.insert(id.clone()),
                Subject::Person | Subject::ProjectFile => false,
            };
        }
        let out = |ids: Vec<NodeId>| async move {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let edges: Vec<hylla_model::Edge> = self
                .storage
                .edges_by_ids_at(&self.scope, &ids, false, &[], at)
                .try_collect()
                .await?;
            Ok::<_, WorkError>(edges)
        };
        let rows_of = |ids: Vec<NodeId>| async move {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let rows: Vec<hylla_model::Node> = self
                .storage
                .nodes_by_ids_at(&self.scope, &ids, at)
                .try_collect()
                .await?;
            Ok::<_, WorkError>(rows)
        };
        let targets = |edges: &[hylla_model::Edge], kind: WorkEdgeKind| -> Vec<NodeId> {
            edges
                .iter()
                .filter(|e| e.relation_kind.as_deref() == Some(kind.as_str()))
                .map(|e| e.to.clone())
                .collect()
        };
        let mut edges = out(entries.union(&attachments).cloned().collect()).await?;
        // A file hangs on a card or on an entry; which one only its target's row says.
        let attached: BTreeSet<NodeId> = edges
            .iter()
            .filter(|e| {
                attachments.contains(&e.from)
                    && e.relation_kind.as_deref() == Some(WorkEdgeKind::AttachedTo.as_str())
            })
            .map(|e| e.to.clone())
            .collect();
        let mut rows = rows_of(attached.iter().cloned().collect()).await?;
        edges.extend(out(attached.iter().cloned().collect()).await?);
        let questions = targets(&edges, WorkEdgeKind::Answers);
        edges.extend(out(questions).await?);
        let mut on: BTreeSet<NodeId> = cards.iter().cloned().collect();
        on.extend(targets(&edges, WorkEdgeKind::On));
        let on: Vec<NodeId> = on.difference(&attached).cloned().collect();
        rows.extend(rows_of(on.clone()).await?);
        edges.extend(out(on).await?);
        // An id reached twice, say as a card and as an entry, has its edges read twice.
        edges.sort_by(|a, b| {
            (
                a.from.as_str(),
                a.to.as_str(),
                &a.relation_kind,
                a.version.version_start,
            )
                .cmp(&(
                    b.from.as_str(),
                    b.to.as_str(),
                    &b.relation_kind,
                    b.version.version_start,
                ))
        });
        edges.dedup_by(|a, b| a == b);
        Ok(SightHead {
            head: self.view_of(rows.into_iter(), edges.into_iter(), at),
            cards,
            entries,
            attachments,
        })
    }
}

/// The node `id` points at through its edge of `kind`, if it has one.
fn edge_to(head: &WorkHead, id: &NodeId, kind: WorkEdgeKind) -> Result<Option<NodeId>, WorkError> {
    match head.edges_from(id) {
        Ok(edges) => Ok(edges.into_iter().find(|e| e.kind == kind).map(|e| e.to)),
        Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => Ok(None),
        Err(other) => Err(other),
    }
}

/// The card the entry `id` is on: through its `on` edge, or for an answer
/// through the question it answers.
fn card_of_entry(head: &WorkHead, id: &NodeId) -> Result<Option<NodeId>, WorkError> {
    match edge_to(head, id, WorkEdgeKind::Answers)? {
        Some(question) => edge_to(head, &question, WorkEdgeKind::On),
        None => edge_to(head, id, WorkEdgeKind::On),
    }
}

/// The card the attachment `id` is on: the card it is attached to, or the
/// card of the entry it is attached to.
fn card_of_attachment(head: &WorkHead, id: &NodeId) -> Result<Option<NodeId>, WorkError> {
    let Some(on) = edge_to(head, id, WorkEdgeKind::AttachedTo)? else {
        return Ok(None);
    };
    match head.node(&on) {
        Ok(node) if node.kind == WorkNodeKind::Card => Ok(Some(on)),
        Ok(_) => card_of_entry(head, &on),
        Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => Ok(None),
        Err(other) => Err(other),
    }
}
