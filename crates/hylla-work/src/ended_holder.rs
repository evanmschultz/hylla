//! What an ended agent leaves on the board. Each unfinished duty it owned or
//! did is marked, and each card holding one gets one addressed comment that
//! names those duties. A card's marks and its comment land in one write.
//!
//! Each session that may hold the queue hears of it when someone holds that
//! name now. Else the developer does, and the work is orphaned. A card agents
//! may not see is told to the developer alone. A card that is gone or archived is marked and told
//! to no one, and the result says why. A duty or a card whose row cannot be
//! read is left alone and counted, and the rest go on.

use std::collections::BTreeMap;

use hylla_model::NodeId;
use hylla_settings::{BoardNames, BoardQueue, QueueStateMeans, SettingsDb, SettingsError};
use hylla_storage::StorageError;
use uuid::Uuid;

use crate::assignment::{AssignmentRecord, HolderEnded};
use crate::queue_holder::HolderObservation;
use crate::sight::{Place, Reader};
use crate::{
    Author, DEVELOPER, Rider, Sight, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind,
    WriteRetry, check_recipients, decode, names_held, now_rfc3339,
};

/// One ended agent, and what a call that marks its work goes by.
#[derive(Debug, Clone, Copy)]
pub struct EndedHolder<'a> {
    /// The ended agent's board name, or any alias of it.
    pub name: &'a str,
    /// The caller's token for this one ending, such as the agent's short id.
    /// A duty already marked with this token is not marked again.
    pub ending: &'a str,
    /// Who writes the marks and the comments.
    pub writer: &'a Author,
    /// The board's queue; `None` when the board declares none.
    pub queue: Option<&'a BoardQueue>,
    /// What agents may see. A comment on a card outside it goes to the
    /// developer alone.
    pub sight: &'a Sight,
    /// Whether the developer is told too when the queue's holder is.
    pub also_developer: bool,
}

/// Who hears that an agent ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedReceivers {
    /// Each receiver by current name, once.
    pub to: Vec<String>,
    /// Whether nobody holds the queue, so the developer alone is told.
    pub orphaned: bool,
}

/// Why a card's duties were marked and no comment was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoNotice {
    /// The card is no longer on the board, so nothing can hang on it.
    CardGone,
    /// The card is archived, and the queue writes no line on an archived card.
    CardArchived,
}

/// What one call did on one card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedCard {
    /// The card.
    pub card: NodeId,
    /// The duties marked, by assignment id, in id order.
    pub duties: Vec<NodeId>,
    /// Who the comment went to; empty when no comment was written.
    pub told: Vec<String>,
    /// Whether nobody held the queue.
    pub orphaned: bool,
    /// Why no comment was written; `None` when one was.
    pub no_notice: Option<NoNotice>,
}

/// What one call did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EndedMarks {
    /// The name is held again, so nothing was read or written.
    pub held_again: bool,
    /// Each card whose duties were marked, in card id order.
    pub cards: Vec<EndedCard>,
    /// How many duties were left unmarked because a row could not be read: a
    /// duty row that does not decode or fails its own check, or a duty whose
    /// card row does not decode. Nothing is written for such a duty, and it is
    /// not reported as on a gone card.
    pub unreadable: usize,
}

/// The names that may hear that `ended` ended, by current name: each of
/// [`BoardQueue::holder_names`] but `ended` itself. Who of them holds a name now
/// is the caller's read, [`crate::names_held`], given to [`ended_receivers`].
#[must_use]
pub fn ended_candidates(
    queue: Option<&BoardQueue>,
    names: &BoardNames,
    ended: &str,
) -> Vec<String> {
    let gone = names.current(ended);
    queue
        .map(|queue| queue.holder_names(names))
        .unwrap_or_default()
        .into_iter()
        .filter(|name| name != gone)
        .collect()
}

/// Who hears that `ended` ended: each of [`ended_candidates`] that is in `held`,
/// the names held now, with the developer too when `also_developer`. The developer
/// named by `holds_by` always counts, since the person holds no session and is
/// always there to be told. Else the developer alone, and the work is orphaned:
/// when there is no queue, when `holds_by` means only `ended` itself, or when no
/// candidate is held.
#[must_use]
pub fn ended_receivers(
    queue: Option<&BoardQueue>,
    names: &BoardNames,
    ended: &str,
    held: &[String],
    also_developer: bool,
) -> EndedReceivers {
    let mut to: Vec<String> = ended_candidates(queue, names, ended)
        .into_iter()
        .filter(|name| name == DEVELOPER || held.contains(name))
        .collect();
    if to.is_empty() {
        return EndedReceivers {
            to: vec![DEVELOPER.to_owned()],
            orphaned: true,
        };
    }
    if also_developer && !to.iter().any(|name| name == DEVELOPER) {
        to.push(DEVELOPER.to_owned());
    }
    EndedReceivers {
        to,
        orphaned: false,
    }
}

/// The comment's text: who ended, each duty it leaves on the card (`None` is
/// the card's one duty), and what to do now.
#[must_use]
pub fn ended_notice(name: &str, duties: &[Option<String>], orphaned: bool) -> String {
    let named: Vec<&str> = duties
        .iter()
        .map(|duty| duty.as_deref().unwrap_or("the card's duty"))
        .collect();
    let next = if orphaned {
        "Nobody holds the queue, so this card is orphaned."
    } else {
        "Reassign it or finish it."
    };
    format!(
        "{name} has ended. Its unfinished work on this card has no holder now: {}. {next}",
        named.join(", ")
    )
}

/// Whether a card's comment is written, and to whom.
enum Fate {
    Told(Vec<String>),
    Untold(NoNotice),
    /// The card's row cannot be read: its duties are left out and counted.
    Unread,
}

/// What every card of one call goes by.
struct Ending<'a> {
    /// The ended name, current.
    gone: String,
    ending: &'a str,
    writer: &'a Author,
    queue: Option<&'a BoardQueue>,
    sight: &'a Sight,
    names: &'a BoardNames,
    receivers: EndedReceivers,
    at: String,
}

impl Ending<'_> {
    /// Whether `record` is unfinished work of the ended name not yet marked
    /// for this ending. With no queue no state says finished.
    fn keeps(&self, record: &AssignmentRecord) -> bool {
        let theirs = [record.owner.as_deref(), record.assignee.as_deref()]
            .into_iter()
            .flatten()
            .any(|name| self.names.current(name) == self.gone);
        let open = self.queue.is_none_or(|queue| {
            queue
                .state(&record.state)
                .is_none_or(|state| state.means != QueueStateMeans::Finished)
        });
        let unmarked = record
            .holder_ended
            .as_ref()
            .is_none_or(|mark| mark.ending != self.ending);
        theirs && open && unmarked
    }

    /// Refuses a comment its own writer would receive, or a receiver list a
    /// reader could not tell apart. A rider skips the checks a plain create
    /// makes, so they are made here.
    fn check_told(&self, fate: &Fate) -> Result<(), WorkError> {
        let Fate::Told(to) = fate else {
            return Ok(());
        };
        check_recipients(to)?;
        let me = self.names.current(self.writer.as_str());
        if let Some(name) = to.iter().find(|name| self.names.current(name) == me) {
            return Err(WorkError::BadRecipient {
                name: name.clone(),
                reason: "it is the one writing the notice",
            });
        }
        Ok(())
    }
}

impl WorkGraph {
    /// Marks every unfinished duty the ended agent `ended.name` owned or did,
    /// and writes one addressed comment per card that names them. A card's
    /// marks and its comment land in one write; each card is its own write.
    ///
    /// Nothing is read or written when the name is held again: then
    /// [`EndedMarks::held_again`] is set. `lock` is the caller's read of the
    /// board-name locks, as for [`crate::names_held`]. Where it cannot answer,
    /// every name counts as held, so the call does nothing.
    ///
    /// Every duty row is read once. A duty counts when its owner or its
    /// assignee means the ended name now, its state does not finish it, and
    /// it does not already carry a mark with `ended.ending`. A second call with
    /// the same token therefore writes nothing; a mark with another token is
    /// replaced. A duty row that cannot be read, or that fails its own check
    /// (decoding checks it), is left unmarked and counted once, by the first
    /// read; a card's duties read again after a rival write do not count it
    /// again. A card row that cannot be read leaves each of its duties
    /// unmarked and counted, with no comment, and the other cards go on. Each
    /// is in [`EndedMarks::unreadable`], so one bad row does not stop the
    /// others.
    ///
    /// Who is told is [`ended_receivers`]. A card agents may not see is told
    /// to the developer alone. A card gone or archived is marked with no
    /// comment, and [`EndedCard::no_notice`] says why.
    ///
    /// # Errors
    /// [`WorkError::SettingsRead`] when `settings.db` cannot say who holds a
    /// name or what names mean; [`WorkError::BadRecipient`] when the writer
    /// would be told, or [`WorkError::BadAssignment`] for a blank token or a
    /// sight that is not an agent's, each before anything is written;
    /// [`WorkError::Drift`] when rival writes to a card's duties outlasted the
    /// declared wait, with earlier cards already written; storage failure.
    pub async fn mark_ended_holder<L>(
        &self,
        settings: &SettingsDb,
        lock: L,
        ended: EndedHolder<'_>,
    ) -> Result<EndedMarks, WorkError>
    where
        L: Fn(&[String]) -> HolderObservation,
    {
        let unread = |e: SettingsError| WorkError::SettingsRead(Box::new(e));
        if ended.sight.reader() != Reader::Agent {
            return Err(WorkError::BadAssignment {
                reason: "an ended holder's notice goes by what agents see, since agents read it"
                    .to_owned(),
            });
        }
        let asked = [ended.name.to_owned()];
        if !names_held(settings, &asked, &lock)
            .await
            .map_err(unread)?
            .is_empty()
        {
            return Ok(EndedMarks {
                held_again: true,
                ..EndedMarks::default()
            });
        }
        let names = settings.board_names().await.map_err(unread)?;
        let gone = names.current(ended.name).to_owned();
        // The person holds no session, so only the sessions are asked.
        let who: Vec<String> = ended_candidates(ended.queue, &names, ended.name)
            .into_iter()
            .filter(|name| name != DEVELOPER)
            .collect();
        let held = names_held(settings, &who, &lock).await.map_err(unread)?;
        let receivers =
            ended_receivers(ended.queue, &names, ended.name, &held, ended.also_developer);
        let ctx = Ending {
            gone,
            ending: ended.ending,
            writer: ended.writer,
            queue: ended.queue,
            sight: ended.sight,
            names: &names,
            receivers,
            at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
        };
        // The mark's own fields are refused here, before any row is read.
        ctx.mark(Vec::new()).check()?;

        let mut unreadable = 0;
        let mut by_card: BTreeMap<NodeId, Vec<WorkNode>> = BTreeMap::new();
        for row in self.assignment_nodes().await? {
            let Ok(node) = decode(&row) else {
                unreadable += 1;
                continue;
            };
            let Some(record) = &node.assignment else {
                unreadable += 1;
                continue;
            };
            if ctx.keeps(record) {
                let card = record.card.clone();
                by_card.entry(card).or_default().push(node);
            }
        }

        // Every card's receivers are checked before the first card is written.
        let mut planned = Vec::with_capacity(by_card.len());
        for (card, mut rows) in by_card {
            rows.sort_by(|a, b| a.id.cmp(&b.id));
            let fate = self.ended_fate(&card, &ctx).await?;
            ctx.check_told(&fate)?;
            planned.push((card, rows, fate));
        }
        let mut cards = Vec::with_capacity(planned.len());
        for (card, rows, fate) in planned {
            if let Some(done) = self
                .mark_ended_card(card, rows, fate, &ctx, &mut unreadable)
                .await?
            {
                cards.push(done);
            }
        }
        Ok(EndedMarks {
            held_again: false,
            cards,
            unreadable,
        })
    }

    /// Whether `card` takes a comment, and to whom.
    async fn ended_fate(&self, card: &NodeId, ctx: &Ending<'_>) -> Result<Fate, WorkError> {
        match self.read_node(card).await {
            Ok(node) if node.archived => Ok(Fate::Untold(NoNotice::CardArchived)),
            Ok(node) => {
                let seen = ctx.sight.sees_place(Place::Card {
                    column: node.column.as_deref(),
                });
                Ok(Fate::Told(if seen {
                    ctx.receivers.to.clone()
                } else {
                    vec![DEVELOPER.to_owned()]
                }))
            }
            Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => {
                Ok(Fate::Untold(NoNotice::CardGone))
            }
            // One card row that does not decode stops only its own duties.
            Err(other) if other.is_row_failure() => Ok(Fate::Unread),
            Err(other) => Err(other),
        }
    }

    /// The duties on `card` the call still marks, read again.
    async fn ended_rows_on(
        &self,
        card: &NodeId,
        ctx: &Ending<'_>,
    ) -> Result<Vec<WorkNode>, WorkError> {
        let mut rows: Vec<WorkNode> = self
            .assignment_nodes_on(card)
            .await?
            .iter()
            .filter_map(|row| decode(row).ok())
            .filter(|node| {
                node.assignment
                    .as_ref()
                    .is_some_and(|record| record.card == *card && ctx.keeps(record))
            })
            .collect();
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(rows)
    }

    /// Marks `rows` on `card`, with the comment `fate` asks for, in one write.
    /// A rival write to the card's duties has them read again and the write
    /// built again. `None` when none is left to mark, or when the card row
    /// cannot be read: then its duties are added to `unreadable` and nothing
    /// is written.
    ///
    /// No test stages the two retries below (a rival write, a card deleted
    /// after its fate was read): a rare edge, card
    /// edge-the-ended-agent-step-has-two-retry-paths-no-test-stages-2026-11-17.
    async fn mark_ended_card(
        &self,
        card: NodeId,
        mut rows: Vec<WorkNode>,
        mut fate: Fate,
        ctx: &Ending<'_>,
        unreadable: &mut usize,
    ) -> Result<Option<EndedCard>, WorkError> {
        let retry = WriteRetry::new(self.lock);
        loop {
            if rows.is_empty() {
                return Ok(None);
            }
            let (told, no_notice) = match &fate {
                Fate::Told(to) => (to.clone(), None),
                Fate::Untold(why) => (Vec::new(), Some(*why)),
                Fate::Unread => {
                    *unreadable += rows.len();
                    return Ok(None);
                }
            };
            let mark = ctx.mark(told.clone());
            let mut revisions = Vec::with_capacity(rows.len());
            let mut duties = Vec::with_capacity(rows.len());
            for read in &rows {
                let mut next = read.clone();
                next.author = ctx.writer.clone();
                next.uuid = Uuid::new_v4();
                let record = next.assignment.as_mut().ok_or_else(|| WorkError::Corrupt {
                    id: read.id.clone(),
                    reason: "an assignment node carries no record".to_owned(),
                })?;
                record.holder_ended = Some(mark.clone());
                record.check()?;
                duties.push(record.duty.clone());
                revisions.push((read.clone(), next));
            }
            let mut riders = Vec::new();
            if let Fate::Told(to) = &fate {
                riders.push(self.ended_rider(&card, ctx, to, &duties)?);
            }
            match self.land_revisions(revisions, riders, None, None).await {
                Ok(()) => {
                    return Ok(Some(EndedCard {
                        duties: rows.into_iter().map(|row| row.id).collect(),
                        card,
                        told,
                        orphaned: ctx.receivers.orphaned,
                        no_notice,
                    }));
                }
                Err(WorkError::Drift { .. }) if retry.again() => {
                    rows = self.ended_rows_on(&card, ctx).await?;
                    fate = self.ended_fate(&card, ctx).await?;
                    ctx.check_told(&fate)?;
                }
                // The card went after its fate was read: read it again, so its
                // duties are marked as a gone card's.
                Err(WorkError::Storage(StorageError::NodeNotFound { id, .. }))
                    if id == card && retry.again() =>
                {
                    rows = self.ended_rows_on(&card, ctx).await?;
                    fate = self.ended_fate(&card, ctx).await?;
                    ctx.check_told(&fate)?;
                }
                Err(other) => return Err(other),
            }
        }
    }

    /// The comment on `card` telling `to` which of its duties lost their holder.
    fn ended_rider(
        &self,
        card: &NodeId,
        ctx: &Ending<'_>,
        to: &[String],
        duties: &[Option<String>],
    ) -> Result<Rider, WorkError> {
        let key = Uuid::new_v4().to_string();
        let mut line = WorkNode::fresh(
            self.id_for(WorkNodeKind::Comment, &key)?,
            WorkNodeKind::Comment,
            ctx.writer.clone(),
            ended_notice(&ctx.gone, duties, ctx.receivers.orphaned),
        );
        line.to = to.to_vec();
        line.notify = Some(true);
        line.sent_at = Some(now_rfc3339().map_err(|reason| WorkError::Clock { reason })?);
        Ok(Rider {
            node: line,
            key,
            links: vec![(WorkEdgeKind::On, card.clone())],
        })
    }
}

impl Ending<'_> {
    /// The mark this call leaves, telling `told`.
    fn mark(&self, told: Vec<String>) -> HolderEnded {
        HolderEnded {
            name: self.gone.clone(),
            ending: self.ending.to_owned(),
            told,
            orphaned: self.receivers.orphaned,
            at: self.at.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use hylla_settings::{BoardAliases, BoardIdentity, HoldsBy, shipped_board_queue};

    use super::*;

    fn names() -> BoardNames {
        BoardNames::new(
            BoardAliases {
                aliases: BTreeMap::from([
                    ("orchestrator".to_owned(), "orch".to_owned()),
                    ("b-old".to_owned(), "b-gone".to_owned()),
                ]),
            },
            Vec::new(),
        )
    }

    fn queue_held_by(name: &str) -> BoardQueue {
        let mut queue = shipped_board_queue().expect("the shipped queue");
        queue.holds_by = HoldsBy::one(name);
        queue
    }

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn ended_holder_the_held_queue_holder_is_told_by_its_current_name() {
        let queue = queue_held_by("orchestrator");
        assert_eq!(
            ended_receivers(Some(&queue), &names(), "b-gone", &list(&["orch"]), false),
            EndedReceivers {
                to: list(&["orch"]),
                orphaned: false,
            }
        );
        assert_eq!(
            ended_receivers(Some(&queue), &names(), "b-gone", &list(&["orch"]), true),
            EndedReceivers {
                to: list(&["orch", DEVELOPER]),
                orphaned: false,
            },
            "the developer too when asked"
        );
    }

    #[test]
    fn ended_holder_with_no_held_holder_the_developer_alone_is_told_and_it_is_orphaned() {
        let orphaned = EndedReceivers {
            to: list(&[DEVELOPER]),
            orphaned: true,
        };
        let queue = queue_held_by("orch");
        assert_eq!(
            ended_receivers(Some(&queue), &names(), "b-gone", &[], true),
            orphaned,
            "nobody holds the queue's name"
        );
        assert_eq!(
            ended_receivers(None, &names(), "b-gone", &list(&["orch"]), true),
            orphaned,
            "no queue"
        );
        let own = queue_held_by("b-old");
        assert_eq!(
            ended_receivers(Some(&own), &names(), "b-gone", &list(&["b-gone"]), true),
            orphaned,
            "the queue's holder is the ended name, under an alias"
        );
    }

    #[test]
    fn ended_holder_a_developer_holder_is_named_once() {
        let queue = queue_held_by(DEVELOPER);
        assert_eq!(
            ended_receivers(Some(&queue), &names(), "b-gone", &[], true),
            EndedReceivers {
                to: list(&[DEVELOPER]),
                orphaned: false,
            }
        );
    }

    /// Under the shipped `holds_by`, `orch` ending is heard by `orch2`, a bound session
    /// the pattern matches.
    /// Red: in `BoardQueue::holder_names`, change `literals.chain(bound)` to `literals`.
    #[test]
    fn ended_holder_another_session_the_pattern_matches_hears_the_holder_end() {
        let queue = shipped_board_queue().expect("the shipped queue");
        let seen = |name: &str| BoardIdentity {
            name: name.to_owned(),
            uuid: format!("uuid-{name}"),
            bound_at: "2026-01-01T00:00:00Z".to_owned(),
            last_seen: "2026-01-01T00:00:00Z".to_owned(),
        };
        let bound = BoardNames::new(BoardAliases::default(), vec![seen("orch"), seen("orch2")]);
        assert_eq!(
            ended_candidates(Some(&queue), &bound, "orch"),
            list(&["orch2"])
        );
        assert_eq!(
            ended_receivers(
                Some(&queue),
                &bound,
                "orch",
                &list(&["orch", "orch2"]),
                false
            ),
            EndedReceivers {
                to: list(&["orch2"]),
                orphaned: false,
            }
        );
    }

    #[test]
    fn ended_holder_the_notice_names_each_duty_and_what_to_do() {
        assert_eq!(
            ended_notice("b-gone", &[None, Some("check".to_owned())], false),
            "b-gone has ended. Its unfinished work on this card has no holder now: the card's \
             duty, check. Reassign it or finish it."
        );
        assert_eq!(
            ended_notice("b-gone", &[Some("check".to_owned())], true),
            "b-gone has ended. Its unfinished work on this card has no holder now: check. \
             Nobody holds the queue, so this card is orphaned."
        );
    }
}
