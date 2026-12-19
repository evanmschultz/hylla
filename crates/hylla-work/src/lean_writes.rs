//! The board's writes on a Lean file. Each action is one
//! [`Storage::lean_board_write`], so it takes one number from the board clock
//! and writes the rows the board design names for it, and nothing else: no
//! version row, no column or order node, no thread line for a change.
//!
//! - A new card: its item row and its place row; a parent is the place row's
//!   `parent`, never a `child_of` link. No change row: the row's own start
//!   and maker record who made it and when.
//! - A comment: its item row and its links (its `on` link to the card). No
//!   change row. Activity on a card ends a saved order, so a card whose place
//!   holds a saved rank gets that rank cleared in the same write.
//! - An edit of a card's title or text: the item row rewritten in place, one
//!   `title` change row holding the older title, one `text` change row
//!   holding a backward patch, or the older text whole every
//!   [`WHOLE_TEXT_EVERY`]th text change and whenever the patch would be
//!   larger.
//! - A move to another column: the place row and one `column` change row
//!   holding the older column; no text.
//! - A pin, an archive, a colour or a parent: the place row and one `pin`,
//!   `archive`, `colour` or `parent` change row holding the older value
//!   (`"true"` or `"false"` for a pin or an archive flag, none for no colour
//!   or no parent); no text.
//! - An assignment: its first write is its item row and its `duty_of` link,
//!   with no change row; each later write rewrites the row in place, and
//!   adds one `owner` change row holding the older assignee only when the
//!   assignee changes.
//! - An answer: its item row, its `answers` link to the question, the
//!   question's row stamped in place, and one `settle` change row on the
//!   question. It ends the saved order of the card the question sits on.
//!
//! Every change to a card ends its saved order, as any activity does: the
//! write that makes it sets the place row's saved rank to none.
//!
//! A card's row keeps the column, pin, archive flag and colour it was made
//! with in its text; on a Lean file its place row is where each lives from
//! then on.
//!
//! The design names no rows for a change of a card's kind, of its
//! recipients or of its editors, nor for a place within a column, so those
//! are refused here, as are deletes, purges, receipts, questions, notices
//! and files.
//!
//! A change names the card's `changed_seq` as its writer read it, never a
//! version uuid: a Lean edit keeps the row and its uuid, so only the number
//! tells a stale write. A write that finds another number is refused as
//! [`WorkError::LeanDrift`] and writes nothing.
//!
//! The reads of a Lean board are not built yet. A Lean graph is opened only
//! by [`WorkGraph::open_lean_writes_at`], which no production path calls.

use std::collections::BTreeSet;
use std::sync::Arc;

use camino::Utf8Path;
use futures::TryStreamExt;
use hylla_config::Cascade;
use hylla_model::{
    ArtifactRef, Edge, EdgeQuery, NodeId, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use hylla_storage::{
    BoardFormat, LeanBoardWrite, LeanChange, LeanChangeField, LeanOp, LeanPlace, Storage,
    StorageError,
};
use hylla_storage_sqlite::{LeanItem, LeanItemState};

use super::{
    AssignmentRecord, Author, BoardChange, CardChange, ChangeLine, DeclaredColumns, EntryMeta,
    Payload, Rider, SettingsApproval, WORK_ARTIFACT_ID, WORK_BRANCH, WorkEdgeKind, WorkError,
    WorkGraph, WorkLimits, WorkNode, WorkNodeKind, check_recipients, checked_tag, decode, encode,
    expect_kind, lean_not_built, line_patch, now_rfc3339, one_plain_line, open_sqlite_at,
};
use crate::assignment::assignment_key;

/// A text change row holds the older text whole once in this many text
/// changes of an item, so a rebuild never walks more patches than this.
/// The developer's answer on the board design: "20".
pub(crate) const WHOLE_TEXT_EVERY: u64 = 20;

/// What a `text` change row stores to rebuild the older text.
#[derive(Debug, PartialEq, Eq)]
struct TextChange {
    /// A backward patch, or the older text whole.
    bytes: Vec<u8>,
    /// Whether `bytes` is the older text whole.
    whole: bool,
    /// The first 8 bytes of the SHA-256 of the older text.
    hash: [u8; 8],
}

/// The change row's bytes for a text going from `old` to `new`, when the
/// item already has `earlier` text change rows.
fn text_change(old: &str, new: &str, earlier: u64) -> TextChange {
    let patch = line_patch::diff(old, new);
    let whole = patch.is_larger_than_whole() || (earlier + 1).is_multiple_of(WHOLE_TEXT_EVERY);
    TextChange {
        bytes: if whole {
            old.as_bytes().to_vec()
        } else {
            patch.to_bytes()
        },
        whole,
        hash: patch.old_hash(),
    }
}

impl WorkGraph {
    /// Opens the Lean board file at `path` for the Lean writes alone. Its
    /// reads are not built yet, so no production path opens one: only tests
    /// do, until they are.
    ///
    /// # Errors
    /// [`StorageError::LeanOnly`] for a file that is not Lean; as
    /// [`open_sqlite_at`]; schema failure.
    #[doc(hidden)]
    pub async fn open_lean_writes_at(
        path: &Utf8Path,
        cascade: &Cascade,
    ) -> Result<Self, WorkError> {
        let storage = Arc::new(open_sqlite_at(path, cascade).await?);
        let refused = StorageError::LeanOnly {
            feature: "the Lean board writes",
        };
        // Read, not written: a file of another format is refused before the
        // schema open could change it.
        let stamped = storage
            .load_board_format()
            .await
            .map_err(StorageError::from)?;
        if stamped != BoardFormat::Lean {
            return Err(refused.into());
        }
        Storage::ensure_schema(storage.as_ref()).await?;
        let format =
            Storage::board_format(storage.as_ref()).ok_or(StorageError::BoardFormatUnreported)?;
        if format != BoardFormat::Lean {
            return Err(refused.into());
        }
        let artifact = ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH)?;
        let scope = Scope::Artifact(artifact.clone());
        Ok(Self {
            format,
            storage: Arc::clone(&storage) as Arc<dyn Storage>,
            artifact,
            scope,
            hylla_data: path.parent().map(|dir| dir.as_std_path().to_path_buf()),
            path: Some(path.to_owned()),
            author_ids: None,
            lock: storage.write_contention(),
            file: Some(storage),
            #[cfg(test)]
            after_vector_scan: None,
            receipt_projection_failure: Arc::new(tokio::sync::Mutex::new(None)),
            addressed_projection_failure: Arc::new(tokio::sync::Mutex::new(None)),
            board: tokio::sync::Mutex::new(None),
            unknown_edge_kinds: Arc::default(),
        })
    }

    /// Writes a new card or comment on a Lean board, after every check a
    /// create makes has passed: one write with its rows, as the module says.
    ///
    /// # Errors
    /// [`WorkError::AlreadyExists`] when the id has a row; a not-built
    /// refusal for any other kind, for files or links riding the item, and
    /// for a create held under open nodes; [`WorkError::LeanDrift`];
    /// storage failure.
    pub(crate) async fn lean_insert(
        &self,
        fresh: WorkNode,
        key: &str,
        links: &[(WorkEdgeKind, NodeId)],
        riders: &[Rider],
        under: &BTreeSet<NodeId>,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        if !riders.is_empty() {
            return Err(lean_not_built("files or links riding a new item"));
        }
        if !under.is_empty() {
            return Err(lean_not_built("a new item held under open nodes"));
        }
        let open = SnapshotWindow::open(Snapshot::new(0));
        let mut ops = vec![LeanOp::MakeNode {
            node: self.row(&fresh, key, open)?,
            maker: fresh.author.as_str().to_owned(),
        }];
        match fresh.kind {
            WorkNodeKind::Card => {
                let column = fresh
                    .column
                    .clone()
                    .ok_or_else(|| lean_not_built("a run's card"))?;
                let mut parent = None;
                let mut edges = Vec::new();
                for (kind, to) in links {
                    if *kind == WorkEdgeKind::ChildOf {
                        parent = Some(to.clone());
                    } else {
                        edges.push(LeanOp::MakeEdge {
                            edge: self.edge(&fresh.id, *kind, to, open),
                        });
                    }
                }
                ops.push(LeanOp::PutPlace {
                    place: LeanPlace {
                        card: fresh.id.clone(),
                        column,
                        saved_rank: None,
                        pinned: fresh.pinned,
                        archived: fresh.archived,
                        colour: fresh.colour.clone(),
                        parent,
                    },
                    expected: None,
                });
                ops.extend(edges);
            }
            WorkNodeKind::Comment => {
                for (kind, to) in links {
                    ops.push(LeanOp::MakeEdge {
                        edge: self.edge(&fresh.id, *kind, to, open),
                    });
                }
                for (_, card) in links.iter().filter(|(kind, _)| *kind == WorkEdgeKind::On) {
                    if self.holds_saved_rank(card).await? {
                        ops.push(LeanOp::ClearSavedRank { card: card.clone() });
                    }
                }
            }
            _ => return Err(lean_not_built("this kind of item on a Lean board")),
        }
        match self
            .land_lean(LeanBoardWrite {
                ops,
                changes: Vec::new(),
            })
            .await
        {
            Ok(_) => Ok((fresh, Vec::new())),
            Err(WorkError::LeanDrift {
                item,
                expected: None,
                found: Some(_),
            }) if item == fresh.id.as_str() => Err(WorkError::AlreadyExists { id: fresh.id }),
            Err(other) => Err(other),
        }
    }

    /// Whether `card` is a placed card that holds a saved rank, so a write
    /// of activity on it ends its saved order. The clear names no number: a
    /// move that lands between this read and that write keeps its column,
    /// and the comment still lands.
    async fn holds_saved_rank(&self, card: &NodeId) -> Result<bool, WorkError> {
        Ok(self
            .lean_state(card)
            .await?
            .and_then(|state| state.place)
            .is_some_and(|place| place.saved_rank.is_some()))
    }

    /// Changes the board card `card` on a Lean board in ONE write, anchored
    /// on `expected`, the card's `changed_seq` as its writer read it: a new
    /// title or text in place, a move to another column, a pin, an archive
    /// flag or a colour, alone or together, with the change rows the module
    /// names. `line` gives who made the change and whom it is sent to; its
    /// words are not stored, as a reader builds them from the change rows. A
    /// change that changes nothing writes nothing and answers `expected`.
    ///
    /// Answers the write's number, the card's `changed_seq` from then on.
    ///
    /// # Errors
    /// A not-built refusal for a change of the card's kind, recipients or
    /// editors, and for a place within a column;
    /// [`WorkError::UndeclaredColumn`]; [`WorkError::EmptyTitle`] or
    /// [`WorkError::BadTitle`]; [`WorkError::BadTag`] for a colour;
    /// [`WorkError::BadRecipient`]; [`WorkError::WrongKind`] or
    /// [`WorkError::NotABoardCard`]; [`WorkError::LeanDrift`] when the card
    /// is no longer at `expected`; a missing card or storage failure.
    pub async fn lean_change_card(
        &self,
        card: &NodeId,
        expected: Snapshot,
        change: CardChange,
        line: ChangeLine,
        columns: &DeclaredColumns,
    ) -> Result<Snapshot, WorkError> {
        let CardChange {
            column,
            pinned,
            archived,
            title,
            body,
            card_kind,
            colour,
            to,
            editors,
        } = change;
        if card_kind.is_some() {
            return Err(lean_not_built("a change of a card's kind on a Lean board"));
        }
        if to.is_some() || editors.is_some() {
            return Err(lean_not_built(
                "a change of a card's recipients or editors on a Lean board",
            ));
        }
        if matches!(
            line.change,
            BoardChange::Reordered { .. }
                | BoardChange::Moved {
                    position: Some(_),
                    ..
                }
        ) {
            return Err(lean_not_built("a place within a column on a Lean board"));
        }
        if let Some(column) = &column {
            columns.admit(column)?;
        }
        if let Some(title) = &title {
            if title.trim().is_empty() {
                return Err(WorkError::EmptyTitle);
            }
            one_plain_line(title)?;
        }
        checked_tag("colour", colour.as_ref().and_then(Option::as_deref))?;
        check_recipients(&line.to)?;
        let LeanItem {
            node: stored,
            state,
        } = self
            .lean_item(card)
            .await?
            .ok_or_else(|| StorageError::NodeNotFound {
                scope: self.scope.clone(),
                id: card.clone(),
            })?;
        let now = decode(&stored)?;
        expect_kind(&now, WorkNodeKind::Card)?;
        require_unmoved(card, expected, state.changed_seq)?;
        let place = state
            .place
            .ok_or_else(|| WorkError::NotABoardCard { id: card.clone() })?;
        line.author
            .enforce_link_text(
                self.author_ids.as_ref(),
                now.check_changed_text(body.as_deref().unwrap_or(&now.body), &now.links),
            )
            .await?;
        let author = self.identified(line.author).await?;
        let stamp = ChangeStamp::new(card, author, &line.to, expected)?;

        let mut changes = Vec::new();
        let mut next = now.clone();
        if let Some(title) = title.filter(|title| now.title.as_ref() != Some(title)) {
            changes.push(LeanChange {
                old_value: now.title.clone(),
                ..stamp.row(card, LeanChangeField::Title)
            });
            next.title = Some(title);
        }
        if let Some(body) = body.filter(|body| *body != now.body) {
            let text = text_change(&now.body, &body, state.text_changes);
            changes.push(LeanChange {
                patch: Some(text.bytes),
                whole: text.whole,
                text_hash: Some(text.hash),
                ..stamp.row(card, LeanChangeField::Text)
            });
            next.body = body;
        }
        let mut placed = place.clone();
        if let Some(column) = column.filter(|column| *column != place.column) {
            changes.push(LeanChange {
                old_value: Some(place.column.clone()),
                ..stamp.row(card, LeanChangeField::Column)
            });
            placed.column = column;
        }
        if let Some(pinned) = pinned.filter(|pinned| *pinned != place.pinned) {
            changes.push(LeanChange {
                old_value: Some(place.pinned.to_string()),
                ..stamp.row(card, LeanChangeField::Pin)
            });
            placed.pinned = pinned;
        }
        if let Some(archived) = archived.filter(|archived| *archived != place.archived) {
            changes.push(LeanChange {
                old_value: Some(place.archived.to_string()),
                ..stamp.row(card, LeanChangeField::Archive)
            });
            placed.archived = archived;
        }
        if let Some(colour) = colour.filter(|colour| *colour != place.colour) {
            changes.push(LeanChange {
                old_value: place.colour.clone(),
                ..stamp.row(card, LeanChangeField::Colour)
            });
            placed.colour = colour;
        }
        if changes.is_empty() {
            return Ok(expected);
        }

        let edited = next != now;
        let mut ops = Vec::new();
        if edited {
            let mut node = stored;
            node.core.content = Some(encode(card, &Payload::of(&next))?);
            ops.push(LeanOp::UpdateNode { node, expected });
        }
        // Activity ends a saved order, so any change writes the place when
        // it holds one.
        if placed != place || place.saved_rank.is_some() {
            ops.push(LeanOp::PutPlace {
                place: LeanPlace {
                    saved_rank: None,
                    ..placed
                },
                // The update above already checked the number under the lock.
                expected: (!edited).then_some(expected),
            });
        }
        self.land_lean(LeanBoardWrite { ops, changes }).await
    }

    /// Puts the board card `card` under the board card `parent`, or under
    /// none, on a Lean board in ONE write anchored on `expected`: its place
    /// row with the new parent and one `parent` change row holding the older
    /// one. The storage refuses, under its lock, a parent that is no card or
    /// that sits below `card`. Asking for the parent it has writes nothing
    /// and answers `expected`.
    ///
    /// Answers the write's number, the card's `changed_seq` from then on.
    ///
    /// # Errors
    /// [`WorkError::SelfParent`]; for a `parent` that is not a board card
    /// [`WorkError::UnknownParent`], [`WorkError::WrongKind`] or
    /// [`WorkError::NotABoardCard`]; [`WorkError::BadRecipient`];
    /// [`WorkError::NotABoardCard`] for a `card` with no place;
    /// [`WorkError::LeanDrift`] when the card is no longer at `expected`; a
    /// parent below the card as the storage's invalid-write refusal; a missing
    /// card or storage failure.
    pub async fn lean_reparent_card(
        &self,
        card: &NodeId,
        expected: Snapshot,
        parent: Option<&NodeId>,
        line: ChangeLine,
    ) -> Result<Snapshot, WorkError> {
        check_recipients(&line.to)?;
        if let Some(parent) = parent {
            if parent == card {
                return Err(WorkError::SelfParent { card: card.clone() });
            }
            self.check_parent(parent).await?;
        }
        let author = self.identified(line.author).await?;
        let state = self
            .lean_state(card)
            .await?
            .ok_or_else(|| StorageError::NodeNotFound {
                scope: self.scope.clone(),
                id: card.clone(),
            })?;
        require_unmoved(card, expected, state.changed_seq)?;
        let place = state
            .place
            .ok_or_else(|| WorkError::NotABoardCard { id: card.clone() })?;
        if place.parent.as_ref() == parent {
            return Ok(expected);
        }
        let stamp = ChangeStamp::new(card, author, &line.to, expected)?;
        let changes = vec![LeanChange {
            old_value: place.parent.as_ref().map(|was| was.as_str().to_owned()),
            ..stamp.row(card, LeanChangeField::Parent)
        }];
        let ops = vec![LeanOp::PutPlace {
            place: LeanPlace {
                parent: parent.cloned(),
                saved_rank: None,
                ..place
            },
            expected: Some(expected),
        }];
        self.land_lean(LeanBoardWrite { ops, changes }).await
    }

    /// Writes the assignment `record` with its `scope_text` on a Lean board
    /// in ONE write, as `author`: with `expected` `None` its first write,
    /// its item row and its `duty_of` link to its card; with
    /// `Some(expected)`, its row rewritten in place, anchored on that
    /// number, and one `owner` change row holding the older assignee when
    /// the assignee changes. A change of anything else alone adds no change
    /// row. The record is written as given: the queue's rules, its settling
    /// and its hand-over lines are the caller's, and are not built on Lean.
    ///
    /// The first write checks that the record's card id names a card and
    /// that the card has a place, the only place a column lives on Lean. A
    /// scope text is held to `limits` when it differs from the stored one,
    /// so a stored scope passes whatever the limit became.
    ///
    /// Answers the assignment's id and the write's number.
    ///
    /// # Errors
    /// [`WorkError::BadAssignment`] for a record that cannot stand, such as
    /// one whose card id names no card, or that waits on itself;
    /// [`WorkError::EmptyBody`] or [`WorkError::TooLong`] for the scope
    /// text; [`WorkError::NotABoardCard`] for a card with no place;
    /// [`WorkError::WrongKind`] for a later write over a row that is no
    /// assignment; [`WorkError::LeanDrift`] for a first write over a row
    /// that exists, or a later one over a number that moved; a missing card
    /// or row, or storage failure.
    pub async fn lean_assign(
        &self,
        record: AssignmentRecord,
        scope_text: String,
        author: Author,
        expected: Option<Snapshot>,
        limits: &WorkLimits,
    ) -> Result<(NodeId, Snapshot), WorkError> {
        record.check()?;
        let id = self.assignment_id(&record.card, record.duty.as_deref())?;
        if record.blocked_by.contains(&id) {
            return Err(WorkError::BadAssignment {
                reason: "an assignment cannot wait on itself".to_owned(),
            });
        }
        let author = self.identified(author).await?;
        let Some(expected) = expected else {
            limits.check_body("scope", &scope_text)?;
            let card = record.card.clone();
            let placed = self
                .lean_state(&card)
                .await?
                .ok_or_else(|| StorageError::NodeNotFound {
                    scope: self.scope.clone(),
                    id: card.clone(),
                })?
                .place
                .is_some();
            if !placed {
                return Err(WorkError::NotABoardCard { id: card });
            }
            let key = assignment_key(&card, record.duty.as_deref());
            let mut fresh =
                WorkNode::fresh(id.clone(), WorkNodeKind::Assignment, author, scope_text);
            fresh.assignment = Some(record);
            let open = SnapshotWindow::open(Snapshot::new(0));
            let ops = vec![
                LeanOp::MakeNode {
                    node: self.row(&fresh, &key, open)?,
                    maker: fresh.author.as_str().to_owned(),
                },
                LeanOp::MakeEdge {
                    edge: self.edge(&id, WorkEdgeKind::DutyOf, &card, open),
                },
            ];
            let seq = self
                .land_lean(LeanBoardWrite {
                    ops,
                    changes: Vec::new(),
                })
                .await?;
            return Ok((id, seq));
        };
        let LeanItem {
            node: stored,
            state,
        } = self
            .lean_item(&id)
            .await?
            .ok_or_else(|| StorageError::NodeNotFound {
                scope: self.scope.clone(),
                id: id.clone(),
            })?;
        let now = decode(&stored)?;
        expect_kind(&now, WorkNodeKind::Assignment)?;
        require_unmoved(&id, expected, state.changed_seq)?;
        if now.body != scope_text {
            limits.check_body("scope", &scope_text)?;
        }
        let held = now.assignment.as_ref().and_then(|was| was.assignee.clone());
        let changes = if held == record.assignee {
            Vec::new()
        } else {
            let stamp = ChangeStamp::new(&id, author.clone(), &[], expected)?;
            vec![LeanChange {
                old_value: held,
                ..stamp.row(&id, LeanChangeField::Owner)
            }]
        };
        let mut next = now;
        next.author = author;
        next.body = scope_text;
        next.assignment = Some(record);
        let mut node = stored;
        node.core.content = Some(encode(&id, &Payload::of(&next))?);
        let seq = self
            .land_lean(LeanBoardWrite {
                ops: vec![LeanOp::UpdateNode { node, expected }],
                changes,
            })
            .await?;
        Ok((id, seq))
    }

    /// Answers `question` on a Lean board in ONE write, as `author`, for the
    /// people `to` names: the answer's item row, its `answers` link to the
    /// question, the question's row stamped with the write's number, and one
    /// `settle` change row on the question. The write checks the question's
    /// number as it was read, and ends the saved order of the card the
    /// question sits on. A question takes one answer: the answer's id is
    /// keyed by the question's, so of racing answers the storage lets one
    /// land, and an answer stored under another id refuses the write.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`] when `question` is not a question;
    /// [`WorkError::DecisionOnly`] for a settings request; a not-built
    /// refusal for a question its card raised about itself, whose words its
    /// answer keeps; [`WorkError::NotABoardCard`] for a question on an item
    /// with no column; [`WorkError::AlreadyAnswered`];
    /// [`WorkError::BadRecipient`]; [`WorkError::LeanDrift`] when the
    /// question changed since it was read; a missing question or card, or
    /// storage failure.
    pub async fn lean_answer(
        &self,
        question: &NodeId,
        author: Author,
        body: String,
        to: Vec<String>,
    ) -> Result<WorkNode, WorkError> {
        check_recipients(&to)?;
        let LeanItem { node: row, state } =
            self.lean_item(question)
                .await?
                .ok_or_else(|| StorageError::NodeNotFound {
                    scope: self.scope.clone(),
                    id: question.clone(),
                })?;
        let asked = decode(&row)?;
        expect_kind(&asked, WorkNodeKind::Question)?;
        if matches!(
            asked.settings_approval,
            Some(SettingsApproval::Request { .. })
        ) {
            return Err(WorkError::DecisionOnly {
                question: question.clone(),
            });
        }
        let mut ends_order = None;
        for edge in self.edges_from(question).await? {
            if edge.kind == WorkEdgeKind::CausedBy {
                return Err(lean_not_built(
                    "the answer to a question its card raised on a Lean board",
                ));
            }
            if edge.kind == WorkEdgeKind::On {
                let place = self
                    .lean_state(&edge.to)
                    .await?
                    .ok_or_else(|| StorageError::NodeNotFound {
                        scope: self.scope.clone(),
                        id: edge.to.clone(),
                    })?
                    .place
                    .ok_or_else(|| WorkError::NotABoardCard {
                        id: edge.to.clone(),
                    })?;
                if place.saved_rank.is_some() {
                    ends_order = Some(edge.to);
                }
            }
        }
        if let Some(answer) = self.lean_answer_of(question).await? {
            return Err(WorkError::AlreadyAnswered {
                question: question.clone(),
                answer,
            });
        }
        let key = row.core.name.to_string();
        // No caller chose this name, so its refusal is damage on the row.
        let id = self
            .id_for(WorkNodeKind::Answer, &key)
            .map_err(|error| WorkError::Corrupt {
                id: question.clone(),
                reason: format!("the stored name makes no answer id: {error}"),
            })?;
        author
            .enforce_link_text(
                self.author_ids.as_ref(),
                crate::check_link_text(None, &body, []),
            )
            .await?;
        let author = self.identified(author).await?;
        let stamp = ChangeStamp::new(question, author.clone(), &to, state.changed_seq)?;
        let mut fresh = WorkNode::fresh(id.clone(), WorkNodeKind::Answer, author, body);
        fresh.sent_at = Some(stamp.at.clone());
        let notify = Some(!to.is_empty());
        fresh.to = to;
        Self::mark_entry(
            &mut fresh,
            EntryMeta {
                label: None,
                notify,
            },
        )?;
        let open = SnapshotWindow::open(Snapshot::new(0));
        let mut ops = vec![
            LeanOp::MakeNode {
                node: self.row(&fresh, &key, open)?,
                maker: fresh.author.as_str().to_owned(),
            },
            LeanOp::MakeEdge {
                edge: self.edge(&id, WorkEdgeKind::Answers, question, open),
            },
            // The question's row as read, rewritten unchanged: the write
            // checks its number and stamps it with the write's.
            LeanOp::UpdateNode {
                node: row,
                expected: state.changed_seq,
            },
        ];
        if let Some(card) = ends_order {
            ops.push(LeanOp::ClearSavedRank { card });
        }
        let write = LeanBoardWrite {
            ops,
            changes: vec![stamp.row(question, LeanChangeField::Settle)],
        };
        match self.land_lean(write).await {
            Ok(_) => Ok(fresh),
            Err(WorkError::LeanDrift {
                item,
                expected: None,
                found: Some(_),
            }) if item == id.as_str() => Err(WorkError::AlreadyAnswered {
                question: question.clone(),
                answer: id,
            }),
            Err(other) => Err(other),
        }
    }

    /// The answer stored for `question`, by its `answers` link. A Lean file
    /// keeps a link row only while it stands, so every row into the question
    /// is read: a start at or after zero holds them all, and keeps the read
    /// off the Legacy index of open links into a target, which a Lean file
    /// does not have.
    async fn lean_answer_of(&self, question: &NodeId) -> Result<Option<NodeId>, WorkError> {
        let rows: Vec<Edge> = self
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                to: Some(question.clone()),
                snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?;
        Ok(rows
            .into_iter()
            .find(|e| e.relation_kind.as_deref() == Some(WorkEdgeKind::Answers.as_str()))
            .map(|e| e.from))
    }

    /// The row and write state of `id`, read in one statement from the file
    /// this graph opened.
    async fn lean_item(&self, id: &NodeId) -> Result<Option<LeanItem>, WorkError> {
        let file = self
            .file
            .as_ref()
            .ok_or_else(|| lean_not_built("a Lean write over storage handed in whole"))?;
        Ok(file
            .lean_item(&self.scope, id)
            .await
            .map_err(StorageError::from)?)
    }

    /// The write state of `id`, read from the file this graph opened.
    async fn lean_state(&self, id: &NodeId) -> Result<Option<LeanItemState>, WorkError> {
        let file = self
            .file
            .as_ref()
            .ok_or_else(|| lean_not_built("a Lean write over storage handed in whole"))?;
        Ok(file
            .lean_item_state(&self.scope, id)
            .await
            .map_err(StorageError::from)?)
    }

    /// Lands one Lean write, its item drift told as [`WorkError::LeanDrift`].
    async fn land_lean(&self, write: LeanBoardWrite) -> Result<Snapshot, WorkError> {
        match self.storage.lean_board_write(&self.scope, &write).await {
            Ok(written) => Ok(written.seq),
            Err(StorageError::LeanWriteDrift {
                item,
                expected,
                found,
            }) => Err(WorkError::LeanDrift {
                item,
                expected,
                found,
            }),
            Err(other) => Err(other.into()),
        }
    }
}

/// Refuses a write over `item` read at `expected` once it is at `found`.
fn require_unmoved(item: &NodeId, expected: Snapshot, found: Snapshot) -> Result<(), WorkError> {
    if found == expected {
        return Ok(());
    }
    Err(WorkError::LeanDrift {
        item: item.as_str().to_owned(),
        expected: Some(expected.value()),
        found: Some(found.value()),
    })
}

/// What every change row of one write shares: when, who, whom its line goes
/// to, and the number the item was written at before it.
struct ChangeStamp {
    at: String,
    author: Author,
    to_list: Option<String>,
    expected: Snapshot,
}

impl ChangeStamp {
    fn new(
        item: &NodeId,
        author: Author,
        to: &[String],
        expected: Snapshot,
    ) -> Result<Self, WorkError> {
        let to_list = if to.is_empty() {
            None
        } else {
            Some(
                serde_json::to_string(to).map_err(|error| WorkError::Corrupt {
                    id: item.clone(),
                    reason: error.to_string(),
                })?,
            )
        };
        Ok(Self {
            at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
            author,
            to_list,
            expected,
        })
    }

    /// A change row of `field` on `item`, holding no older value yet.
    fn row(&self, item: &NodeId, field: LeanChangeField) -> LeanChange {
        LeanChange {
            item: item.clone(),
            at: self.at.clone(),
            author: self.author.as_str().to_owned(),
            field,
            old_value: None,
            old_written_seq: Some(self.expected),
            patch: None,
            whole: false,
            text_hash: None,
            to_list: self.to_list.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text change row holds a backward patch, or the older text whole on
    /// every twentieth text change and whenever the patch would be larger;
    /// each rebuilds the older text and carries its hash.
    #[test]
    fn a_text_change_holds_a_patch_or_the_older_text_whole() {
        let old: String = (0..40).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 7\n", "line seven\n");
        let cases = [
            ("the first change", old.as_str(), new.as_str(), 0, false),
            (
                "the nineteenth change",
                old.as_str(),
                new.as_str(),
                18,
                false,
            ),
            ("the twentieth change", old.as_str(), new.as_str(), 19, true),
            ("the fortieth change", old.as_str(), new.as_str(), 39, true),
            ("a patch larger than the text", "a\n", "b\n", 0, true),
        ];
        for (case, old, new, earlier, whole) in cases {
            let change = text_change(old, new, earlier);
            assert_eq!(change.whole, whole, "{case}");
            let rebuilt = if change.whole {
                String::from_utf8(change.bytes.clone()).expect("text")
            } else {
                let patch = line_patch::Patch::from_bytes(&change.bytes).expect("patch");
                assert_eq!(patch.old_hash(), change.hash, "{case}");
                line_patch::apply(&patch, new).expect("apply")
            };
            assert_eq!(rebuilt, old, "{case}");
            assert_eq!(change.hash, line_patch::diff(old, new).old_hash(), "{case}");
        }
    }
}
