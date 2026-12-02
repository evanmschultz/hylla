//! A reader's owed items, kept current from what changed since it last read.
//!
//! [`WorkGraph::recipient_head_cached_at`] decides what a reader is owed by a
//! pass over every item ever addressed to it, so each read costs what the
//! reader was ever sent. A reader that reads often holds a [`RecipientCursor`]
//! instead. Each [`advance`](RecipientCursor::advance) asks storage what
//! changed after the cursor, checks again only the items those changes can
//! affect, and reads the head again only when a change reaches what the
//! reader holds. A write that reaches nothing the reader holds costs it no
//! payload row.
//!
//! The cursor lives in memory only: storing it would itself be a write that
//! wakes every other reader. A new cursor starts with today's full read.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use hylla_model::{NodeId, Snapshot};
use hylla_storage::{StorageError, WorkChange, WorkChanges, WorkReceiptStage};

use super::{WorkHead, follows};
use crate::{BoardChange, LinkTarget, WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind};

#[cfg(test)]
#[path = "cursor_tests.rs"]
mod tests;

/// Why an advance read the reader's items whole, as
/// [`WorkGraph::recipient_head_cached_at`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullReadReason {
    /// The cursor held nothing yet.
    NoCursor,
    /// The reader goes by other names than the ones the cursor was read for.
    NamesChanged,
    /// More changed than the cursor's limit.
    Overflow,
    /// A receipt the storage could not read: the full read's decoder reports
    /// it, so it is never handed on as data.
    Unreadable,
    /// The board's mark is below the cursor, so the file is not the one the
    /// cursor was read from.
    MarkBelowCursor,
    /// The storage does not report what changed.
    Unsupported,
    /// An item's version at the new mark is not among the changes, which
    /// should report every version opened after the cursor.
    UnnamedVersion,
}

/// What one [`RecipientCursor::advance`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorAdvance {
    /// The head was read whole at the board's mark.
    Full(FullReadReason),
    /// Nothing that changed reaches what the reader holds. The head is the
    /// one held before, still pinned where it was read, and a caller may keep
    /// everything it derived from it.
    Skipped,
    /// A change reached what the reader holds: the items it can affect were
    /// checked again, and the head was read again at the new mark.
    Applied {
        /// How many items were checked again.
        rechecked: usize,
    },
}

impl CursorAdvance {
    /// Whether the head is the one held before this advance.
    #[must_use]
    pub fn is_skip(&self) -> bool {
        matches!(self, Self::Skipped)
    }
}

/// What the reader knows, besides its head, that decides whether a change
/// reaches it.
#[derive(Debug, Clone, Copy)]
pub struct CursorWake<'a> {
    /// The items the reader's session has handed over. Its own Delivered
    /// receipt on one of these changes nothing it will hand over, so that
    /// write does not make it read again.
    pub sent: &'a HashSet<NodeId>,
    /// Whether delivery holds back cards that wait on a question. Then a
    /// question or answer written anywhere may release a held item, so it
    /// moves the head to the new mark.
    pub waiting: bool,
}

/// One reader's owed items and the head that renders them, kept current by
/// [`advance`](Self::advance). In memory only, one per reader.
///
/// After any advance that is not [`CursorAdvance::Skipped`], the head equals
/// what [`WorkGraph::recipient_head_cached_at`] builds for the same names at
/// [`upto`](Self::upto). After a skip it keeps the pin it was read at, and
/// equals that read in every row, edge and owed item, and in every receipt
/// by the names except a Delivered receipt on an item in
/// [`CursorWake::sent`]. Receipts by other recipients
/// on held items are not reported by the changes, so they may lag until the
/// next read of the head; no reader acts on another recipient's receipt.
pub struct RecipientCursor {
    limit: NonZeroU32,
    held: Option<Held>,
}

/// What a cursor holds between two advances.
struct Held {
    /// The names the head was read for.
    names: Vec<String>,
    /// The mark every change at or below was folded in at.
    upto: Snapshot,
    head: WorkHead,
    /// The items the head was read for: what the reader is owed.
    owed: HashSet<NodeId>,
    /// Every id whose change can alter the head: each row it holds, each end
    /// of each edge it holds, and each id a held row links to or names.
    watched: HashSet<NodeId>,
}

impl Held {
    fn new(names: &[String], upto: Snapshot, head: WorkHead) -> Result<Self, WorkError> {
        let owed = head.delivery_candidates.clone().unwrap_or_default();
        let watched = watched(&head)?;
        Ok(Self {
            names: names.to_vec(),
            upto,
            head,
            owed,
            watched,
        })
    }
}

impl RecipientCursor {
    /// A cursor that holds nothing yet. Its first advance is a full read.
    /// `limit` is the most changes one advance folds in; more read the head
    /// whole instead.
    #[must_use]
    pub fn new(limit: NonZeroU32) -> Self {
        Self { limit, held: None }
    }

    /// The head as of the last advance, `None` before the first.
    #[must_use]
    pub fn head(&self) -> Option<&WorkHead> {
        self.held.as_ref().map(|held| &held.head)
    }

    /// The mark the last advance folded every change in at, `None` before
    /// the first. The next advance reads the changes after it.
    #[must_use]
    pub fn upto(&self) -> Option<Snapshot> {
        self.held.as_ref().map(|held| held.upto)
    }

    /// Brings the cursor to the board's latest write for a reader going by
    /// `names`.
    ///
    /// Reads the head whole, as today, when the cursor holds nothing, the
    /// names changed, more than the limit changed, a receipt cannot be read,
    /// the board's mark is below the cursor, or the storage does not report
    /// changes. Otherwise it folds the changes in. The cursor always moves to
    /// the mark the change read reports, never to the largest number among
    /// the changes: a row above that mark comes again next time.
    ///
    /// # Errors
    /// As [`WorkGraph::recipient_head_cached_at`], or a storage failure
    /// reading the changes. A failure leaves the cursor holding nothing, so
    /// the next advance reads the head whole.
    pub async fn advance(
        &mut self,
        work: &WorkGraph,
        names: &[String],
        wake: CursorWake<'_>,
    ) -> Result<CursorAdvance, WorkError> {
        let held = self.held.take();
        let (held, advance) = step(work, names, wake, self.limit, held).await?;
        self.held = Some(held);
        Ok(advance)
    }
}

/// One advance from `held` to a new holding.
async fn step(
    work: &WorkGraph,
    names: &[String],
    wake: CursorWake<'_>,
    limit: NonZeroU32,
    held: Option<Held>,
) -> Result<(Held, CursorAdvance), WorkError> {
    let Some(held) = held else {
        return full_read(work, names, None, None, FullReadReason::NoCursor).await;
    };
    if held.names != names {
        return full_read(
            work,
            names,
            None,
            Some(&held.head),
            FullReadReason::NamesChanged,
        )
        .await;
    }
    let changes = match work
        .storage
        .work_changes_since(&work.scope, names, held.upto, limit)
        .await
    {
        Ok(changes) => changes,
        Err(StorageError::WorkChangesUnsupported { .. }) => {
            return full_read(
                work,
                names,
                None,
                Some(&held.head),
                FullReadReason::Unsupported,
            )
            .await;
        }
        Err(error) => return Err(error.into()),
    };
    if let Some(reason) = needs_full_read(&held, &changes) {
        return full_read(work, names, Some(changes.upto), Some(&held.head), reason).await;
    }
    let reach = Reach::of(&held, &changes.changes, wake);
    if !reach.relevant {
        let mut held = held;
        held.upto = changes.upto;
        return Ok((held, CursorAdvance::Skipped));
    }
    apply(work, held, changes.upto, reach).await
}

/// Today's read of the reader's items at `at`, or at the board's mark.
async fn full_read(
    work: &WorkGraph,
    names: &[String],
    at: Option<Snapshot>,
    previous: Option<&WorkHead>,
    reason: FullReadReason,
) -> Result<(Held, CursorAdvance), WorkError> {
    let at = match at {
        Some(at) => at,
        None => work.high_water().await?,
    };
    let (head, _, _) = work.recipient_head_cached_at(names, at, previous).await?;
    Ok((Held::new(names, at, head)?, CursorAdvance::Full(reason)))
}

/// Why `changes` cannot be folded into `held`, if they cannot.
fn needs_full_read(held: &Held, changes: &WorkChanges) -> Option<FullReadReason> {
    if changes.overflow {
        Some(FullReadReason::Overflow)
    } else if changes.upto < held.upto {
        Some(FullReadReason::MarkBelowCursor)
    } else if changes
        .changes
        .iter()
        .any(|change| matches!(change, WorkChange::Unreadable { .. }))
    {
        Some(FullReadReason::Unreadable)
    } else {
        None
    }
}

/// What a batch of changes reaches in a holding.
struct Reach {
    /// Whether any change can alter the head.
    relevant: bool,
    /// The items whose owed state may have changed: owed items touched or
    /// with a new receipt, and items whose new version is addressed.
    recheck: HashSet<NodeId>,
    /// Every version opened, by id: its number and whether it is addressed
    /// to the names.
    opened: HashMap<NodeId, Vec<(Snapshot, bool)>>,
}

impl Reach {
    fn of(held: &Held, changes: &[WorkChange], wake: CursorWake<'_>) -> Self {
        let mut reach = Self {
            relevant: false,
            recheck: HashSet::new(),
            opened: HashMap::new(),
        };
        for change in changes {
            reach.fold(held, change, wake);
        }
        reach
    }

    /// A row or edge end `id` changed.
    fn touch(&mut self, held: &Held, id: &NodeId) {
        if held.watched.contains(id) {
            self.relevant = true;
        }
        if held.owed.contains(id) {
            self.recheck.insert(id.clone());
        }
    }

    fn fold(&mut self, held: &Held, change: &WorkChange, wake: CursorWake<'_>) {
        match change {
            WorkChange::Node {
                id,
                kind,
                seq,
                closed,
                addressed,
            } => {
                if !closed {
                    self.opened
                        .entry(id.clone())
                        .or_default()
                        .push((*seq, *addressed));
                }
                if *addressed {
                    self.relevant = true;
                    self.recheck.insert(id.clone());
                }
                self.touch(held, id);
                let thread = [WorkNodeKind::Question, WorkNodeKind::Answer]
                    .iter()
                    .any(|of| of.as_str() == kind.as_str());
                if wake.waiting && thread {
                    self.relevant = true;
                }
            }
            WorkChange::Edge {
                from, to, relation, ..
            } => {
                self.touch(held, from);
                self.touch(held, to);
                if wake.waiting && waiting_edge(from, relation.as_deref()) {
                    self.relevant = true;
                }
            }
            WorkChange::Receipt { item, stage, .. } => {
                if held.owed.contains(item) {
                    self.recheck.insert(item.clone());
                }
                let own_delivery =
                    *stage == WorkReceiptStage::Delivered && wake.sent.contains(item);
                if held.watched.contains(item) && !own_delivery {
                    self.relevant = true;
                }
            }
            // Never folded: `needs_full_read` sends any of these to the full read.
            WorkChange::Unreadable { .. } => self.relevant = true,
        }
    }
}

/// Whether an edge can change whether a card waits on a question: an answer,
/// or a question put on a card.
fn waiting_edge(from: &NodeId, relation: Option<&str>) -> bool {
    relation == Some(WorkEdgeKind::Answers.as_str())
        || (relation == Some(WorkEdgeKind::On.as_str())
            && WorkNodeKind::of_id(from) == Some(WorkNodeKind::Question))
}

/// Folds relevant changes into `held` at `upto`: checks the candidate rule
/// again for the items they can affect, keeps every other owed item, and
/// reads the head for the owed items as the full read does.
async fn apply(
    work: &WorkGraph,
    held: Held,
    upto: Snapshot,
    reach: Reach,
) -> Result<(Held, CursorAdvance), WorkError> {
    let mut ids: Vec<NodeId> = reach.recheck.iter().cloned().collect();
    ids.sort();
    let mut receipt_rows = HashMap::new();
    let mut kept = Vec::new();
    if !ids.is_empty() {
        let rows = work.validation_rows_at(&ids, upto).await?;
        let mut addressed = Vec::with_capacity(ids.len());
        for id in &ids {
            // An item with no row at the mark is owed nothing.
            let Some(row) = rows.get(id) else {
                continue;
            };
            let start = row.version.snapshot_start;
            let now = if start > held.upto {
                let opened = reach
                    .opened
                    .get(id)
                    .and_then(|opens| opens.iter().find(|(seq, _)| *seq == start));
                match opened {
                    Some((_, flag)) => *flag,
                    None => {
                        return full_read(
                            work,
                            &held.names,
                            Some(upto),
                            Some(&held.head),
                            FullReadReason::UnnamedVersion,
                        )
                        .await;
                    }
                }
            } else {
                // The version the cursor judged: addressed exactly when it
                // was owed, since a new receipt can only take an item away.
                held.owed.contains(id)
            };
            if now {
                addressed.push(id.clone());
            }
        }
        kept = work
            .owed_among_at(addressed, &rows, &held.names, upto, &mut receipt_rows)
            .await?;
    }
    let mut owed: Vec<NodeId> = held
        .owed
        .iter()
        .filter(|id| !reach.recheck.contains(*id))
        .cloned()
        .chain(kept)
        .collect();
    owed.sort();
    let head = work
        .support_head_with_receipts_at(owed, None, upto, Some(&held.head), receipt_rows)
        .await?;
    let advance = CursorAdvance::Applied {
        rechecked: ids.len(),
    };
    Ok((Held::new(&held.names, upto, head)?, advance))
}

/// Every id whose change can alter `head`: what hydration read, followed or
/// looked for. An id hydration looked for and did not find is here too, so a
/// row that appears under it later is seen. The target of an edge hydration
/// does not follow is not: its row is never read.
///
/// # Errors
/// A held row that does not decode; hydration decoded each one already.
fn watched(head: &WorkHead) -> Result<HashSet<NodeId>, WorkError> {
    let mut ids: HashSet<NodeId> = head.rows.keys().cloned().collect();
    for edge in head.from.values().flatten() {
        ids.insert(edge.from.clone());
        if follows(edge) {
            ids.insert(edge.to.clone());
        }
    }
    for row in head.rows.keys() {
        let node = head.node_ref(row)?;
        for link in &node.links {
            match &link.target {
                LinkTarget::Card { id } => {
                    ids.insert(id.clone());
                }
                LinkTarget::Comment { id, card } => {
                    ids.insert(id.clone());
                    ids.extend(card.iter().cloned());
                }
                LinkTarget::File { attachment, .. } => {
                    ids.insert(attachment.clone());
                }
                LinkTarget::Person { .. } => {}
            }
        }
        if let Some(BoardChange::Reparented { from, to }) = &node.change {
            ids.extend(from.iter().cloned());
            ids.extend(to.iter().cloned());
        }
    }
    Ok(ids)
}
