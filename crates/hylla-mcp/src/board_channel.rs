//! Sends every board item addressed to this serve's channel author into its
//! Claude Code session, over the Claude Code channel extension
//! (`notifications/claude/channel`), and records each hand-off.
//!
//! Items are written by ANOTHER process — the desktop app, the phone through
//! it, or another agent's serve — so this serve cannot see them happen; it
//! polls `work.db` at the declared interval and reads the board only when
//! something was written. It also looks for work its session is owed, at channel
//! start and at the interval `board.queue` declares.
//!
//! Delivery is at least once until the recipient says it read the item. A
//! `delivered` receipt records that this serve handed the item over; only a
//! `received` receipt, which `hylla_card_ack` writes, stops it being offered
//! to the next session. `delivered` cannot be the stop: Claude Code drops
//! every event from a channel it has not approved, and the gate's probe copy
//! of this serve may be the one that sent it.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use hylla_model::{NodeId, Snapshot};
use hylla_work::settings_request::DecisionsAhead;
use hylla_work::{
    Author, BoardChange, Reader, ReceiptStage, Sight, WorkEdgeKind, WorkError, WorkGraph, WorkHead,
    WorkNode, WorkNodeKind,
};
use rmcp::model::{CustomNotification, ServerNotification};
use rmcp::service::{Peer, RoleServer, ServiceError};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

mod delivered;
mod recipient_read;
mod send_slice;

/// Experimental capability key Claude Code registers a channel listener for.
pub const CHANNEL_CAPABILITY: &str = "claude/channel";
/// Notification method Claude Code reads a channel event from.
pub const CHANNEL_METHOD: &str = "notifications/claude/channel";
/// What the first line of an item offered again ends with.
pub const SENT_AGAIN: &str = "(sent again: not yet acknowledged)";

/// What this serve sends and how often it looks.
#[derive(Debug, Clone)]
pub struct BoardChannel {
    poll_interval: Duration,
    author: Author,
    card: Option<String>,
    /// This serve's hold on its name, kept for as long as the channel lives.
    claim: Option<Arc<hylla_settings::BoardNameClaim>>,
}

impl BoardChannel {
    /// Sends items addressed to `author` — on `card` only, when the serve is
    /// pinned to one.
    #[must_use]
    pub fn new(poll_interval: Duration, author: Author, card: Option<String>) -> Self {
        Self {
            poll_interval,
            author,
            card,
            claim: None,
        }
    }

    /// The same channel, holding `claim` on its name until the serve ends.
    #[must_use]
    pub fn holding(self, claim: hylla_settings::BoardNameClaim) -> Self {
        Self {
            claim: Some(Arc::new(claim)),
            ..self
        }
    }

    /// Whether this serve holds the live lock on `name` and speaks as exactly
    /// it. The lock is on the literal name, so an alias of it proves nothing: a
    /// serve on a name that later became an alias of `name` never held `name`.
    pub(crate) fn holds_name(&self, name: &str) -> bool {
        self.card.is_none()
            && self.author.as_str() == name
            && self.claim.as_ref().is_some_and(|c| c.name() == name)
    }

    /// The live claim only when this unpinned channel speaks under its exact name.
    pub(crate) fn live_claim(&self) -> Option<&hylla_settings::BoardNameClaim> {
        self.claim
            .as_deref()
            .filter(|claim| self.holds_name(claim.name()))
    }

    /// Whether this serve is one the queue's holders write through: it speaks as a
    /// current board name, not an alias, holds that name by its live lock
    /// ([`Self::holds_name`]), and `queue`'s `holds_by` matches it
    /// ([`hylla_settings::BoardQueue::holds`]). A call with no author of its own asks
    /// this alone; a call naming an author also checks that it is this serve's.
    pub(crate) fn serve_is_holder(
        &self,
        names: &hylla_settings::BoardNames,
        queue: &hylla_settings::BoardQueue,
    ) -> bool {
        let me = self.author.as_str();
        names.current(me) == me && self.holds_name(me) && queue.holds(names, me)
    }

    /// Who the channel speaks for: the recipient its items are addressed to,
    /// and the writer of every receipt it records.
    #[must_use]
    pub fn author(&self) -> &Author {
        &self.author
    }

    /// The same channel, speaking for `author` instead.
    #[must_use]
    pub fn speaking_as(self, author: Author) -> Self {
        Self { author, ..self }
    }

    /// The card key a pinned serve is held to.
    #[must_use]
    pub fn card(&self) -> Option<&str> {
        self.card.as_deref()
    }

    /// How to read the rest of a card's thread: a pinned serve reads only its
    /// own card, and a policy may keep the orchestrator's board read without
    /// its card read. Both reads leave the thread out unless asked.
    fn read_hint(&self) -> &'static str {
        if self.card.is_some() {
            "hylla_card_get with include_threads true"
        } else {
            "hylla_card_get with the event's card_id and include_threads true, \
             or hylla_board_get with card_ids and include_threads true"
        }
    }

    /// What to do with a line naming next work: nothing a serve cannot call.
    fn queue_hint(&self, offers_queue: bool) -> &'static str {
        if self.card.is_none() && offers_queue {
            "\nA line naming your next work only points: call hylla_board_next to read that work."
        } else {
            ""
        }
    }

    /// What Claude is told about the events when the server connects.
    /// `offers_queue` says whether this serve's scope allows the queue's read.
    pub(crate) fn instructions(&self, offers_queue: bool) -> String {
        format!(
            "Board events arrive as <channel kind=\"card|comment|board_change|answer|follow_up|question\" card_id=… item_id=…>.\n\
             Each one is a board item addressed to you, carried in full.\n\
             Read the rest of the card's thread with {}.\n\
             After reading one, call hylla_card_ack with card_key set to its card_id, and its item_id.{}",
            self.read_hint(),
            self.queue_hint(offers_queue)
        )
    }
}

/// Why a serve may not write as the queue's holder, in words that say how to start one
/// that may. A serve speaking as an older name of a session `queue` is held by is told
/// that name's current one; any other is told the names `holds_by` matches.
pub(crate) fn holder_not_bound_reason(
    channel: Option<&BoardChannel>,
    names: &hylla_settings::BoardNames,
    queue: &hylla_settings::BoardQueue,
) -> String {
    if let Some(channel) = channel {
        let bound = channel.author().as_str();
        let current = names.current(bound);
        if current != bound && queue.holds(names, bound) {
            return format!(
                "this serve holds {bound}, an older name of {current}; start a serve with \
                 --board-channel {current}"
            );
        }
    }
    format!(
        "only a serve started with --board-channel under a name holds_by matches ({}), \
         holding that name's lock, may do this",
        queue.holds_by.describe()
    )
}

/// The name a `--board-channel` session goes by, read before it serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardName {
    /// The name the session speaks and is addressed as: the one given, or
    /// the current name it is an alias of.
    pub author: Author,
    /// The older name the serve was started with, when it was an alias.
    pub alias: Option<String>,
}

/// The name a session started as `name` goes by: an older name means the
/// identity it is an alias of, so one session never answers to two
/// identities. Writes nothing: [`bind_board_name`] records it once the
/// session has started.
///
/// # Errors
/// [`hylla_settings::SettingsError`] for a read failure or a name outside
/// the board's character set.
pub async fn board_name(
    settings: &hylla_settings::SettingsDb,
    name: &Author,
) -> Result<BoardName, hylla_settings::SettingsError> {
    let names = settings.board_names().await?;
    let current = names.current(name.as_str()).to_owned();
    let alias = (current != name.as_str()).then(|| name.as_str().to_owned());
    if let Some(reason) = hylla_config::board_name_refusal(&current) {
        return Err(hylla_settings::SettingsError::InvalidBoardNames {
            reason: format!("{current:?} {reason}"),
        });
    }
    let author =
        Author::named(current).map_err(|e| hylla_settings::SettingsError::InvalidBoardNames {
            reason: e.to_string(),
        })?;
    Ok(BoardName { author, alias })
}

/// Records that a session bound `name`, so anyone on the board can address
/// it from then on; a name bound before keeps its first id. Called once the
/// client has asked to start, so a serve that never starts leaves no name
/// behind.
///
/// # Errors
/// [`hylla_settings::SettingsError`] for a refused name or a failed write.
pub async fn bind_board_name(
    settings: &hylla_settings::SettingsDb,
    name: &Author,
) -> Result<hylla_settings::BoardIdentity, hylla_settings::SettingsError> {
    settings
        .board_identity_bind(name.as_str(), &uuid::Uuid::now_v7().to_string())
        .await
}

/// How often a running session marks its name as still connected. The
/// picker's window is counted in whole days, so an hour is far finer than
/// anything it decides, and a long-lived session never drops off the list.
const STILL_CONNECTED_EVERY: Duration = Duration::from_secs(60 * 60);

/// A board-channel failure. Every one ends the serve: a watcher that stopped
/// quietly would leave the session waiting on items that never arrive.
///
/// A person reads each line, so each names its cause once and the way back. A
/// cause is held, not chained: the CLI prints a chained cause again after the
/// line, and the way back must stay at its end.
#[derive(Debug, thiserror::Error)]
pub enum BoardChannelError {
    /// Reading or writing `work.db` failed while the session ran.
    #[error(
        "board channel could not use work.db: {}; the serve ends so the session can reconnect \
         (/mcp)",
        one_line(.0)
    )]
    Work(WorkError),
    /// Reading the board's names or columns from `settings.db` failed while
    /// the session ran.
    #[error(
        "board channel could not read settings.db: {}; the serve ends so the session can \
         reconnect (/mcp)",
        one_line(.0)
    )]
    Settings(hylla_settings::SettingsError),
    /// The notification could not be written to the client. A person reads this line, so it names
    /// the cause once, in plain words, and the way back. The cause is held, not chained, because a
    /// chained cause is printed again after the line, with the transport's type names.
    #[error(
        "board channel could not send an event: {}; the serve ends so the session can reconnect \
         (/mcp)",
        plain_cause(.0)
    )]
    Send(ServiceError),
    /// The channel is on but this serve holds no work graph to watch.
    #[error("board channel is on, but this serve has no work.db to watch")]
    NoWorkGraph,
}

impl From<WorkError> for BoardChannelError {
    fn from(error: WorkError) -> Self {
        Self::Work(error)
    }
}

impl From<hylla_settings::SettingsError> for BoardChannelError {
    fn from(error: hylla_settings::SettingsError) -> Self {
        Self::Settings(error)
    }
}

/// `cause`'s own words on one line: the serve's error is one stderr line, and a
/// cause may carry a stored value with line breaks in it.
pub(crate) fn one_line(cause: &dyn std::fmt::Display) -> String {
    cause
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Why a send failed, in words a person reads. A failed write carries the system's own reason;
/// rmcp's text for it names the transport's Rust types, which tell a person nothing.
fn plain_cause(error: &ServiceError) -> String {
    let ServiceError::TransportSend(send) = error else {
        return error.to_string();
    };
    write_cause(&*send.error)
}

/// Why a write to the client failed: the system's own reason, from the first
/// [`std::io::Error`] among `error` and its causes.
pub(crate) fn write_cause(error: &(dyn std::error::Error + 'static)) -> String {
    let mut cause = Some(error);
    while let Some(current) = cause {
        if let Some(io) = current.downcast_ref::<std::io::Error>() {
            return io.kind().to_string();
        }
        cause = current.source();
    }
    "the client's connection refused the write".to_owned()
}

/// One event, ready to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChannelEvent {
    /// The item the event carries.
    pub(crate) item: NodeId,
    /// When the item was sent, then its id: oldest goes first.
    order: (Option<OffsetDateTime>, String),
    pub(crate) replay: bool,
    pub(crate) content: String,
    pub(crate) meta: BTreeMap<&'static str, String>,
}

impl ChannelEvent {
    fn notification(&self) -> ServerNotification {
        ServerNotification::CustomNotification(CustomNotification::new(
            CHANNEL_METHOD,
            Some(serde_json::json!({ "content": self.content, "meta": self.meta })),
        ))
    }
}

/// A question's one line: its title, else the first line of its body.
fn headline(question: &WorkNode) -> String {
    question
        .title
        .clone()
        .unwrap_or_else(|| question.body.lines().next().unwrap_or_default().to_owned())
}

/// A question in full: its title, when it has one, over its whole body.
fn whole(question: &WorkNode) -> String {
    let body = question.body.trim();
    match question.title.as_deref().map(str::trim) {
        Some(title) if !title.is_empty() && title != body => format!("{title}\n{body}"),
        _ => body.to_owned(),
    }
}

/// A card in full: its title over its text.
fn whole_card(card: &WorkNode, title: &str) -> String {
    let body = card.body.trim();
    if body.is_empty() {
        title.to_owned()
    } else {
        format!("{title}\n{body}")
    }
}

/// `head` over `text`, with nothing after the line break when `text` is blank.
fn lines(head: String, text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        head
    } else {
        format!("{head}\n{text}")
    }
}

/// The one edge of `kind` leaving `id`, if any.
fn edge_to(head: &WorkHead, id: &NodeId, kind: WorkEdgeKind) -> Result<Option<NodeId>, WorkError> {
    Ok(head
        .edges_from(id)?
        .into_iter()
        .find(|e| e.kind == kind)
        .map(|e| e.to))
}

/// The card `item` is, or hangs on.
fn card_of(head: &WorkHead, item: &WorkNode) -> Result<Option<NodeId>, WorkError> {
    match item.kind {
        WorkNodeKind::Card => Ok(Some(item.id.clone())),
        WorkNodeKind::Comment | WorkNodeKind::Question => edge_to(head, &item.id, WorkEdgeKind::On),
        WorkNodeKind::Answer => match edge_to(head, &item.id, WorkEdgeKind::Answers)? {
            Some(question) => edge_to(head, &question, WorkEdgeKind::On),
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

/// The question `question` follows up, when it is a follow-up.
fn followed(head: &WorkHead, question: &NodeId) -> Result<Option<WorkNode>, WorkError> {
    for edge in head.edges_from(question)? {
        if edge.kind == WorkEdgeKind::CausedBy {
            let target = head.node(&edge.to)?;
            if target.kind == WorkNodeKind::Question {
                return Ok(Some(target));
            }
        }
    }
    Ok(None)
}

/// What one scan found waiting for the channel's author, who goes by every
/// name in `names`: its current name and each alias of it.
/// Nothing on a card in a column that is the person's alone (`private`) goes
/// out, whoever it names, save the one line saying the card
/// went in; that line shows the card by its key alone, since its title may
/// have changed inside. A card is in the column `decided` leaves it in: the
/// person's decision takes effect when it is recorded, before the board holds it.
pub(crate) async fn due_events(
    head: &mut WorkHead,
    channel: &BoardChannel,
    names: &[String],
    sent: &HashSet<NodeId>,
    private: &BTreeSet<String>,
    decided: &DecisionsAhead,
) -> Result<Vec<ChannelEvent>, WorkError> {
    let pending = due_items(head, channel, names, sent, private, decided)?;
    // Question text has the same reader authority as the channel that carries it.
    let sight = Sight::new(Reader::Agent, private.clone());
    let mut pairs = Vec::new();
    for due in &pending {
        match due.item.kind {
            WorkNodeKind::Answer => {
                if let Some(question) = edge_to(head, &due.item.id, WorkEdgeKind::Answers)? {
                    pairs.push((question, due.card.id.clone()));
                }
            }
            WorkNodeKind::Question => {
                let question = followed(head, &due.item.id)?
                    .map_or_else(|| due.item.id.clone(), |prior| prior.id);
                pairs.push((question, due.card.id.clone()));
            }
            _ => {}
        }
    }
    head.prepare_question_words(&sight, &pairs).await?;
    let mut events = Vec::new();
    for due in pending {
        events.push(
            event(
                head,
                &sight,
                &due.item,
                &due.said,
                &due.card,
                &due.card_key,
                &due.title,
                due.again,
                due.files,
                due.adder.as_deref(),
            )
            .await?,
        );
    }
    events.sort_by(|a, b| (a.replay, &a.order).cmp(&(b.replay, &b.order)));
    Ok(events)
}

/// One item [`due_events`] sends, with what its line is made from.
struct DueItem {
    item: WorkNode,
    said: String,
    card: WorkNode,
    card_key: String,
    title: String,
    again: bool,
    files: usize,
    adder: Option<String>,
}

/// Which items are due, by the rule [`due_events`] sends by. It reads no storage, so a
/// read that needs only which items are due asks this and renders no line.
fn due_items(
    head: &WorkHead,
    channel: &BoardChannel,
    names: &[String],
    sent: &HashSet<NodeId>,
    private: &BTreeSet<String>,
    decided: &DecisionsAhead,
) -> Result<Vec<DueItem>, WorkError> {
    let me = |name: &str| names.iter().any(|n| n == name);
    let mut pending = Vec::new();
    let hidden_in = |card: &NodeId, holds: Option<&str>| {
        decided
            .column_of(card, holds)
            .is_some_and(|column| private.contains(column))
    };
    for (item, card_id, card_key) in addressed_items(head, channel, names, sent)? {
        let card = head.node(&card_id)?;
        // A card sent out of the person's own column reaches each reader
        // as the line that sent it, which carries the whole card; the card
        // itself would tell them twice.
        if item.kind == WorkNodeKind::Card && head.sent_whole_to(&card_id, names)? {
            continue;
        }
        let current_column = head.column_of(&card_id)?;
        let hidden = hidden_in(&card_id, current_column.as_deref());
        let went_in = matches!(
            item.change,
            Some(BoardChange::Moved {
                concealed: true,
                ..
            })
        );
        if hidden && !went_in {
            continue;
        }
        let receipts = head.receipts_of(&item.id)?;
        let mine = |stage| receipts.iter().any(|r| me(&r.to) && r.stage == stage);
        if mine(ReceiptStage::Received) {
            continue;
        }
        let again = mine(ReceiptStage::Delivered);
        let files = head.attachments_of(&item.id)?.len();
        let title = if hidden {
            card_key.clone()
        } else {
            card.title.clone().unwrap_or_else(|| card_key.clone())
        };
        // A re-parent line names each parent now, and one in the person's
        // own columns only as a private card.
        let sees = |id: &NodeId| {
            head.column_of(id)
                .map_or(true, |column| !hidden_in(id, column.as_deref()))
        };
        let said = item.words(|id| head.line_name(id, sees(id)))?;
        // A card the reader was added to later is their one notice, so it
        // names who added them.
        let adder = match item.kind {
            WorkNodeKind::Card => added_by(head, &card_id, &me)?,
            _ => None,
        };
        pending.push(DueItem {
            item: item.clone(),
            said,
            card,
            card_key,
            title,
            again,
            files,
            adder,
        });
    }
    Ok(pending)
}

/// Shared eligibility for live delivery and pending reads. Suppression writes no receipt.
pub(crate) async fn declared_due_events(
    work: &WorkGraph,
    head: &WorkHead,
    events: Vec<ChannelEvent>,
    decided: &DecisionsAhead,
    policy: Option<&hylla_settings::BoardDeliverySettings>,
    eligibility: &mut std::collections::BTreeMap<NodeId, bool>,
) -> Result<Vec<ChannelEvent>, WorkError> {
    let Some(policy) = policy else {
        return Ok(events);
    };
    let needs_waiting = policy
        .skip_states
        .contains(&hylla_settings::BoardDeliveryState::Waiting);
    let mut excluded = BTreeSet::new();
    // The caller owns this cache for one pinned scan, including every pending page batch.
    for event in &events {
        let item = head.node_ref(&event.item)?;
        let Some(card_id) = card_of(head, item)? else {
            continue;
        };
        if let Some(skipped) = eligibility.get(&card_id) {
            if *skipped {
                excluded.insert(card_id);
            }
            continue;
        }
        let card = head.node_ref(&card_id)?;
        let column = decided.column_of(&card_id, card.column.as_deref());
        if policy.skips(card.archived, false, column) {
            eligibility.insert(card_id.clone(), true);
            excluded.insert(card_id);
            continue;
        }
        if needs_waiting {
            // Addressed projections omit questions sent to other readers. Use the
            // owning thread at the same pin, never an unrelated board discussion.
            let thread = work.card_thread_head_at(&card_id, head.at()).await?;
            let mut waiting = false;
            for question in thread.sources_into(&card_id, hylla_work::WorkEdgeKind::On) {
                if thread.node_ref(&question)?.kind == WorkNodeKind::Question
                    && thread
                        .sources_into(&question, hylla_work::WorkEdgeKind::Answers)
                        .is_empty()
                    && decided.on_question(&question).is_none()
                {
                    waiting = true;
                    break;
                }
            }
            let skipped = policy.skips(card.archived, waiting, column);
            eligibility.insert(card_id.clone(), skipped);
            if skipped {
                excluded.insert(card_id);
            }
        } else {
            eligibility.insert(card_id, false);
        }
    }
    let mut kept = Vec::new();
    for event in events {
        let item = head.node_ref(&event.item)?;
        if card_of(head, item)?.is_none_or(|card| !excluded.contains(&card)) {
            kept.push(event);
        }
    }
    Ok(kept)
}

/// The items in `head` addressed to this reader and not sent yet, inside its pin if it has
/// one, each with its card's id and key. Where a card is does not enter into this: what
/// decides that is read for these items.
fn addressed_items<'h>(
    head: &'h WorkHead,
    channel: &BoardChannel,
    names: &[String],
    sent: &HashSet<NodeId>,
) -> Result<Vec<(&'h WorkNode, NodeId, String)>, WorkError> {
    let me = |name: &str| names.iter().any(|n| n == name);
    let mut items = Vec::new();
    for kind in [
        WorkNodeKind::Card,
        WorkNodeKind::Comment,
        WorkNodeKind::Question,
        WorkNodeKind::Answer,
    ] {
        for id in head.ids_of(kind) {
            if sent.contains(&id) || !head.is_delivery_candidate(&id) {
                continue;
            }
            let item = head.node_ref(&id)?;
            // An entry that says it notifies no one is recorded, never sent.
            if me(item.author.as_str())
                || !item.to.iter().any(|to| me(to))
                || item.notify == Some(false)
            {
                continue;
            }
            let Some(card_id) = card_of(head, item)? else {
                continue;
            };
            let card_key = head.key(&card_id)?.to_owned();
            if channel.card.as_deref().is_some_and(|pin| pin != card_key) {
                continue;
            }
            items.push((item, card_id, card_key));
        }
    }
    Ok(items)
}

/// The decisions on the cards a scan of `head` can send or name: each addressed item's
/// card, and every card its line names. A damaged decision on any other card stops nothing
/// this reader is sent. A reader with no such card asks about no request.
///
/// # Errors
/// A damaged decision on one of those cards, since nothing then says where that card is; a
/// row [`due_events`] would fail on too; a `settings.db` or work read failure.
pub(crate) async fn decisions_a_scan_needs(
    work: &WorkGraph,
    head: &WorkHead,
    (channel, names, sent): (&BoardChannel, &[String], &HashSet<NodeId>),
    settings: &hylla_settings::SettingsDb,
) -> Result<DecisionsAhead, WorkError> {
    let mut cards = BTreeSet::new();
    for (item, card, _) in addressed_items(head, channel, names, sent)? {
        cards.insert(card);
        item.words(|named| {
            cards.insert(named.clone());
            Ok::<_, WorkError>(String::new())
        })?;
    }
    if cards.is_empty() {
        return Ok(DecisionsAhead::default());
    }
    DecisionsAhead::read_on_cards(work, head, settings, &cards).await
}

/// What is due to the session going by `names` and has no Received receipt from
/// it, by the same rule that decides what a channel sends, so "due" has one
/// definition. Read-only: the projection refreshes behind the pending tool write,
/// so its read is not used here.
///
/// No column is treated as private below, because each item is then authorized
/// on its own card through `sight`, which also drops the one line a channel
/// would send about a card going private.
///
/// A card's age starts when one of `names` was added to it, since a card keeps
/// its creation time and a name added today would otherwise read as long
/// overdue. An item that cannot say when it was sent makes the whole answer
/// Unknown: dropping it would claim less was pending than is.
///
/// An item on a card the declared delivery row skips is never sent, so it can never
/// be received, and it is left out. A declared `waiting` skip needs each card's
/// thread, which this read does not take, so with one declared any due item makes
/// the answer Unknown: a session must never read as quiet over an item it is never sent.
///
/// # Errors
/// A malformed row.
pub(crate) fn unreceived_items(
    head: &WorkHead,
    who: &Author,
    names: &[String],
    sight: &hylla_work::Sight,
    delivery: Option<&hylla_settings::BoardDeliverySettings>,
) -> Result<hylla_work::Observed<Vec<hylla_work::UnreceivedItem>>, WorkError> {
    let channel = BoardChannel::new(Duration::ZERO, who.clone(), None);
    let mut items = Vec::new();
    let mut due = due_items(
        head,
        &channel,
        names,
        &HashSet::new(),
        &BTreeSet::new(),
        &DecisionsAhead::default(),
    )?;
    // The order a channel sends in: new before sent again, then oldest first.
    let sent_of = |item: &WorkNode| {
        item.sent_at
            .as_deref()
            .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok())
    };
    due.sort_by(|a, b| {
        (a.again, sent_of(&a.item), a.item.id.as_str()).cmp(&(
            b.again,
            sent_of(&b.item),
            b.item.id.as_str(),
        ))
    });
    for due in due {
        // The card's own column, not the one a pending decision puts it in, which the
        // live channel reads: they differ only while such a decision moves a card across
        // a skipped column. Card holes-delivery-decided-column-2026-11-05.
        if delivery.is_some_and(|d| d.skips(due.card.archived, false, due.card.column.as_deref())) {
            continue;
        }
        let id = due.item.id.clone();
        let is_card = due.item.kind == WorkNodeKind::Card;
        let subject = if is_card {
            hylla_work::Subject::Card(&id)
        } else {
            hylla_work::Subject::Entry(&id)
        };
        if !sight.sees(head, None, subject)? {
            continue;
        }
        if delivery.is_some_and(|d| {
            d.skip_states
                .contains(&hylla_settings::BoardDeliveryState::Waiting)
        }) {
            return Ok(hylla_work::Observed::Unknown);
        }
        let added = if is_card {
            added_at(head, &id, names)?
        } else {
            None
        };
        let sent = sent_of(&due.item);
        let Some(sent_at) = added.unwrap_or(sent) else {
            return Ok(hylla_work::Observed::Unknown);
        };
        items.push(hylla_work::UnreceivedItem { item: id, sent_at });
    }
    Ok(hylla_work::Observed::Known(items))
}

/// When the newest recipients line on `card` added one of `names`: `None` when
/// no line did, and an inner `None` when that line cannot say.
fn added_at(
    head: &WorkHead,
    card: &NodeId,
    names: &[String],
) -> Result<Option<Option<OffsetDateTime>>, WorkError> {
    let mut newest: Option<Option<OffsetDateTime>> = None;
    for id in head.sources_into(card, WorkEdgeKind::On) {
        let line = head.node_ref(&id)?;
        let adds = matches!(
            &line.change,
            Some(BoardChange::Recipients { added, .. }) if added.iter().any(|a| names.contains(a))
        );
        if !adds {
            continue;
        }
        let at = line
            .sent_at
            .as_deref()
            .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok());
        if at.is_none() {
            return Ok(Some(None));
        }
        if newest.is_none_or(|was| at > was) {
            newest = Some(at);
        }
    }
    Ok(newest)
}

/// Who last added a reader going by `me` to `card`'s own recipients, from
/// the newest recipients line on it that adds them; `None` when no line does,
/// as for a reader the card was made for.
fn added_by(
    head: &WorkHead,
    card: &NodeId,
    me: &impl Fn(&str) -> bool,
) -> Result<Option<String>, WorkError> {
    let mut newest: Option<(Option<String>, WorkNode)> = None;
    for id in head.sources_into(card, WorkEdgeKind::On) {
        let line = head.node(&id)?;
        let adds = matches!(
            &line.change,
            Some(BoardChange::Recipients { added, .. }) if added.iter().any(|a| me(a))
        );
        if !adds {
            continue;
        }
        let at = line.sent_at.clone();
        if newest.as_ref().is_none_or(|(was, _)| at >= *was) {
            newest = Some((at, line));
        }
    }
    Ok(newest.map(|(_, line)| line.author.as_str().to_owned()))
}

/// The event for `item` on `card`, which it names as `title`; `said` is what
/// a board change line says to this reader, and `adder` who added this
/// reader to the card's own recipients after it was made.
#[allow(clippy::too_many_arguments)]
async fn event(
    head: &WorkHead,
    sight: &Sight,
    item: &WorkNode,
    said: &str,
    card: &WorkNode,
    card_key: &str,
    title: &str,
    again: bool,
    files: usize,
    adder: Option<&str>,
) -> Result<ChannelEvent, WorkError> {
    let who = item.author.as_str();
    let mut meta = BTreeMap::from([
        ("card_id", card_key.to_owned()),
        ("item_id", item.id.to_string()),
        ("to", item.to.join(",")),
    ]);
    let (kind, first, rest) = match item.kind {
        WorkNodeKind::Card => (
            "card",
            match adder {
                Some(adder) => format!("{adder} added you to card {card_key}: {title}"),
                None => format!("{who} made card {card_key}: {title}"),
            },
            item.body.clone(),
        ),
        // A board change: the line says what changed. A card leaving the
        // person's own column is sent whole, since nothing of it was before.
        WorkNodeKind::Comment if item.change.is_some() => {
            let change = item.change.as_ref().map(BoardChange::action);
            meta.insert("action", change.unwrap_or_default().to_owned());
            let revealed = matches!(item.change, Some(BoardChange::Moved { revealed: true, .. }));
            let rest = if revealed {
                format!("{said}\n\n{}", whole_card(card, title))
            } else {
                said.to_owned()
            };
            (
                "board_change",
                format!("{who} changed {card_key} \"{title}\":"),
                rest,
            )
        }
        WorkNodeKind::Comment => (
            "comment",
            format!("{who} commented on {card_key} \"{title}\":"),
            item.body.clone(),
        ),
        WorkNodeKind::Answer => {
            let question_id = edge_to(head, &item.id, WorkEdgeKind::Answers)?
                .ok_or_else(|| corrupt(item, "an answer answers no question"))?;
            let mut question = head.node(&question_id)?;
            (question.title, question.body) =
                head.card_question_words(sight, &question, &card.id).await?;
            let automatic = head
                .edges_from(&question_id)?
                .iter()
                .any(|edge| edge.kind == WorkEdgeKind::CausedBy && edge.to == card.id);
            let words = if automatic {
                whole(&question)
            } else {
                headline(&question)
            };
            meta.insert("question_id", question_id.to_string());
            meta.insert("answer_id", item.id.to_string());
            (
                "answer",
                format!("{who} answered: {words}"),
                item.body.clone(),
            )
        }
        WorkNodeKind::Question => match followed(head, &item.id)? {
            Some(mut original) => {
                (original.title, original.body) =
                    head.card_question_words(sight, &original, &card.id).await?;
                meta.insert("question_id", original.id.to_string());
                meta.insert("follow_up_id", item.id.to_string());
                (
                    "follow_up",
                    format!("{who} asked a follow-up on: {}", headline(&original)),
                    whole(item),
                )
            }
            None => {
                let mut question = item.clone();
                (question.title, question.body) =
                    head.card_question_words(sight, &question, &card.id).await?;
                meta.insert("question_id", item.id.to_string());
                (
                    "question",
                    format!("{who} asked on {card_key} \"{title}\":"),
                    whole(&question),
                )
            }
        },
        other => return Err(corrupt(item, &format!("a {other:?} is not a board item"))),
    };
    meta.insert("kind", kind.to_owned());
    let first = if again {
        format!("{first} {SENT_AGAIN}")
    } else {
        first
    };
    let mut content = lines(first, &rest);
    // A card read keeps the card's own files and links but leaves its thread out
    // unless asked, so an entry's are read by the entry alone.
    let read = if matches!(item.kind, WorkNodeKind::Card) {
        "hylla_card_get"
    } else {
        "hylla_board_entry_get"
    };
    if files > 0 {
        let noun = if files == 1 { "file" } else { "files" };
        content.push_str(&format!("\n{files} {noun}: {read}"));
    }
    // The text names each link only by its key; what the key points at is read off the card.
    let linked = item.links.len();
    if linked > 0 {
        let noun = if linked == 1 { "link" } else { "links" };
        content.push_str(&format!("\n{linked} {noun}: {read}"));
    }
    let sent_at = item
        .sent_at
        .as_deref()
        .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok());
    Ok(ChannelEvent {
        item: item.id.clone(),
        order: (sent_at, item.id.to_string()),
        replay: again,
        content,
        meta,
    })
}

fn corrupt(item: &WorkNode, reason: &str) -> WorkError {
    WorkError::Corrupt {
        id: item.id.clone(),
        reason: reason.to_owned(),
    }
}

/// Watches `work.db` for items addressed to the channel's author.
pub(crate) struct Watcher {
    channel: BoardChannel,
    work: Arc<WorkGraph>,
    /// Where the columns are declared, read at each look so a column made
    /// the person's alone holds back what is on its cards from the next one.
    /// A serve with no `settings.db` declares no columns, so none is private.
    settings: Option<hylla_settings::SettingsDb>,
    /// The write the last scan read up to; `None` before the first, so the
    /// first poll reads the board whatever was written while no one watched.
    last: Option<Snapshot>,
    /// Items this serve handed over: within one session an item goes once.
    sent: HashSet<NodeId>,
    rows_read: usize,
    /// What the session is owed, carried from one poll to the next.
    read: recipient_read::RecipientRead,
    #[cfg(test)]
    stages_us: [u128; 2],
    /// When this session last marked its name as still connected.
    marked: Option<tokio::time::Instant>,
    /// The person's columns as the session's tool list last named them;
    /// `None` before the first look.
    columns: Option<Vec<hylla_settings::BoardColumnDecl>>,
    /// Samples taken before the last successful reads, kept separately so a
    /// tool-list check cannot consume an eligibility change.
    columns_completed: Option<hylla_settings::SettingsChangeToken>,
    eligibility_completed: Option<hylla_settings::SettingsChangeToken>,
    /// The rows a scan's answer depends on, as the last scan found them; `None`
    /// when a write landed during that scan, so the next tick scans again.
    eligibility_rows: Option<hylla_settings::BoardDeliveryToken>,
    /// The newest settings sample at which those rows were still as the last
    /// scan found them. Every session's heartbeat moves the whole-file sample,
    /// so a moved sample is checked against the rows before the board is read.
    eligibility_checked: Option<hylla_settings::SettingsChangeToken>,
    work_completed: Option<i64>,
    /// How often to look for work this session is owed, as last read from the queue;
    /// `None` while no queue declares it.
    owed_every: Option<Duration>,
    /// The settings sample [`Self::owed_every`] was read at. A tick only compares it,
    /// so a usual tick pays nothing and a redeclared interval still counts at once.
    owed_declared: Option<hylla_settings::SettingsChangeToken>,
    /// When this session last looked; `None` until the look at channel start.
    owed_looked: Option<tokio::time::Instant>,
    #[cfg(test)]
    read_calls: ReadCalls,
}

/// Hands `who` the work it is owed, under what the board declares now.
async fn hand_over_owed(
    work: &WorkGraph,
    settings: &hylla_settings::SettingsDb,
    who: &str,
) -> Result<Option<NodeId>, BoardChannelError> {
    let Some(queue) = settings.board_queue().await? else {
        return Ok(None);
    };
    let names = settings.board_names().await?;
    queue.check_names(&names)?;
    let columns = hylla_work::board_columns(settings).await?;
    let settled = hylla_work::board_settled(settings).await?;
    let sight = hylla_work::Sight::of(hylla_work::Reader::Agent, &columns);
    let handed = work
        .queue_owed_check(
            who,
            hylla_work::QueueRules {
                queue: &queue,
                sight: &sight,
                names: &names,
                columns: &columns,
                settled: &settled,
            },
        )
        .await?;
    Ok(handed.map(|row| row.id))
}

/// Counts calls at the real read boundary, not returned rows: an empty board
/// must still expose a redundant high-water query.
#[cfg(test)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct ReadCalls {
    high_water: usize,
    head: usize,
    columns: usize,
    /// Reads of the queue's row by a look.
    owed_queue: usize,
    /// Refusals of that row said in the log.
    owed_refused: usize,
    /// Looks that went on to ask what is owed.
    owed_looks: usize,
}

impl Watcher {
    /// Nothing counts as seen: the first poll offers every item still waiting.
    pub(crate) fn start(
        channel: BoardChannel,
        work: Arc<WorkGraph>,
        settings: Option<hylla_settings::SettingsDb>,
    ) -> Self {
        Self {
            channel,
            work,
            settings,
            last: None,
            sent: HashSet::new(),
            rows_read: 0,
            read: recipient_read::RecipientRead::new(),
            #[cfg(test)]
            stages_us: [0; 2],
            marked: None,
            columns: None,
            columns_completed: None,
            eligibility_completed: None,
            eligibility_rows: None,
            eligibility_checked: None,
            work_completed: None,
            owed_every: None,
            owed_declared: None,
            owed_looked: None,
            #[cfg(test)]
            read_calls: ReadCalls::default(),
        }
    }

    /// Hands this session what it is owed when the declared interval has passed, so
    /// a row with no offer, from a push that failed or a stop since spent, does not
    /// leave it waiting, whether it asks or not. A line lost after it landed left its
    /// offer standing: that is for this channel's replay, not for a look.
    /// A failure is logged and the session goes on: its channel and its tools matter
    /// more, and the next look tries again. A pinned serve has no queue, and a serve
    /// with no `settings.db` or no declared queue has no interval, so each does nothing.
    /// Call [`Self::columns_changed`] first: its sample says if the row may have moved.
    async fn look_for_owed(&mut self) {
        self.look_for_owed_at(tokio::time::Instant::now).await;
    }

    async fn look_for_owed_at(&mut self, clock: impl FnOnce() -> tokio::time::Instant) {
        let (Some(settings), None) = (&self.settings, &self.channel.card) else {
            return;
        };
        let recipient = self.channel.author.as_str();
        if self.owed_declared != self.columns_completed {
            #[cfg(test)]
            {
                self.read_calls.owed_queue += 1;
            }
            match settings.board_queue().await {
                Ok(queue) => {
                    self.owed_every =
                        queue.map(|queue| Duration::from_secs(u64::from(queue.owed_check_seconds)));
                    self.owed_declared = self.columns_completed;
                }
                // A refused row stays refused until it is written again, so it is
                // said once per write of settings rather than on every tick.
                Err(error @ hylla_settings::SettingsError::CorruptRow(_)) => {
                    #[cfg(test)]
                    {
                        self.read_calls.owed_refused += 1;
                    }
                    tracing::error!(
                        recipient,
                        %error,
                        "the board's queue row is refused, so this serve looks for no owed work"
                    );
                    self.owed_every = None;
                    self.owed_declared = self.columns_completed;
                }
                Err(error) => {
                    tracing::error!(recipient, %error, "the board's queue could not be read");
                    return;
                }
            }
        }
        let Some(every) = self.owed_every else {
            return;
        };
        let now = clock();
        if self
            .owed_looked
            .is_some_and(|at| now.duration_since(at) < every)
        {
            return;
        }
        self.owed_looked = Some(now);
        #[cfg(test)]
        {
            self.read_calls.owed_looks += 1;
        }
        match hand_over_owed(&self.work, settings, recipient).await {
            Ok(Some(row)) => tracing::info!(recipient, %row, "owed work handed over"),
            Ok(None) => {}
            Err(error) => {
                tracing::error!(recipient, %error, "the look for owed work failed; the serve goes on");
            }
        }
    }

    /// Whether the person's columns changed since the last look. The first
    /// look only notes them: the session read its tool list as it started.
    /// A serve with no `settings.db` declares no columns, so none change.
    pub(crate) async fn columns_changed(&mut self) -> Result<bool, BoardChannelError> {
        let Some(settings) = &self.settings else {
            return Ok(false);
        };
        let token = settings.change_token().await?;
        if self.columns_completed == Some(token) {
            return Ok(false);
        }
        #[cfg(test)]
        {
            self.read_calls.columns += 1;
        }
        let now = hylla_work::board_columns(settings).await?.list().to_vec();
        let changed = self.columns.as_ref().is_some_and(|was| *was != now);
        self.columns = Some(now);
        self.columns_completed = Some(token);
        Ok(changed)
    }

    /// Marks the channel's name as still connected when the last mark is
    /// [`STILL_CONNECTED_EVERY`] old, so a session running for days stays in
    /// the recipient picker. A card-pinned serve is no session to pick, and a
    /// serve with no `settings.db` has nowhere to mark it.
    pub(crate) async fn mark_connected(&mut self) -> Result<(), BoardChannelError> {
        let (Some(settings), None) = (&self.settings, &self.channel.card) else {
            return Ok(());
        };
        if self
            .marked
            .is_some_and(|at| at.elapsed() < STILL_CONNECTED_EVERY)
        {
            return Ok(());
        }
        bind_board_name(settings, &self.channel.author).await?;
        self.marked = Some(tokio::time::Instant::now());
        Ok(())
    }

    /// Rows the last board read returned; shown, never gated on.
    #[cfg(test)]
    pub(crate) fn rows_read(&self) -> usize {
        self.rows_read
    }

    /// The items due now, oldest first; the board is read only when something
    /// was written since the last look.
    pub(crate) async fn poll(&mut self) -> Result<Vec<ChannelEvent>, BoardChannelError> {
        self.poll_after_sample(|| std::future::ready(())).await
    }

    // Keep the sample/read boundary explicit so a commit there can be exercised
    // without scheduling assumptions or a second polling implementation.
    async fn poll_after_sample<F, Fut>(
        &mut self,
        after_sample: F,
    ) -> Result<Vec<ChannelEvent>, BoardChannelError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        self.poll_between(after_sample, |_| std::future::ready(()))
            .await
    }

    // As `poll_after_sample`, with the scan's own boundaries explicit too:
    // `at_stage` runs at each stage of the scan where the person's columns can
    // change unseen by what the scan has read.
    async fn poll_between<F, Fut, G, Gut>(
        &mut self,
        after_sample: F,
        at_stage: G,
    ) -> Result<Vec<ChannelEvent>, BoardChannelError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
        G: Fn(recipient_read::ScanStage) -> Gut,
        Gut: std::future::Future<Output = ()>,
    {
        // Sample before reading. A commit during any read then invalidates the
        // next tick, rather than being mistaken for state already processed.
        // The whole-file sample is the cheap test. Only when it moved does the
        // tick read the rows a scan depends on, so a session's heartbeat, which
        // moves it on every serve, costs a few small rows and no board read.
        let (settings_token, rows) = match &self.settings {
            Some(settings) => {
                let token = settings.change_token().await?;
                let rows = if Some(token) == self.eligibility_checked {
                    None
                } else {
                    Some(settings.board_delivery_token().await?)
                };
                (Some(token), rows)
            }
            None => (None, None),
        };
        let work_token = self.work.data_version().await?;
        after_sample().await;
        let settings_same = settings_token == self.eligibility_checked
            || matches!((&rows, &self.eligibility_rows), (Some(now), Some(then)) if now == then);
        if settings_same {
            self.eligibility_checked = settings_token;
        }
        if self.last.is_some()
            && settings_same
            && work_token.is_some()
            && work_token == self.work_completed
        {
            return Ok(Vec::new());
        }
        #[cfg(test)]
        {
            self.read_calls.high_water += 1;
        }
        let poll_started = std::time::Instant::now();
        let written = self.work.high_water().await?;
        let high_water_us = poll_started.elapsed().as_micros();
        // The cursor's mark, once held: a skipped read keeps the head, and so
        // `last`, where they were.
        if self.read.upto().or(self.last) == Some(written) && settings_same {
            self.work_completed = work_token;
            return Ok(Vec::new());
        }
        #[cfg(test)]
        {
            self.read_calls.head += 1;
        }
        let poll = (poll_started, high_water_us);
        let scan = match self
            .scan_owed(settings_token, settings_same, poll, at_stage)
            .await
        {
            Ok(scan) => scan,
            Err(error) => {
                // What the cursor folded in was never handed over.
                self.read.forget();
                return Err(error);
            }
        };
        // A read that kept its head changes neither `last` nor the settings
        // the send queue was built under, so `run` keeps that queue.
        if let Some(at) = scan.at {
            self.last = Some(at);
            self.rows_read = scan.rows_read;
            self.eligibility_completed = settings_token;
        }
        self.work_completed = work_token;
        self.eligibility_checked = settings_token;
        // No rows sampled means the sample matched the last check, so the
        // rows kept from then still hold.
        if !scan.settled {
            self.eligibility_rows = None;
        } else if rows.is_some() {
            self.eligibility_rows = rows;
        }
        Ok(scan.events)
    }

    /// Records that `event` was handed over, so this serve never sends it
    /// again and the item shows as delivered.
    #[cfg(test)]
    pub(crate) async fn delivered(
        &mut self,
        event: &ChannelEvent,
    ) -> Result<(), BoardChannelError> {
        self.delivered_batch(std::slice::from_ref(event)).await
    }

    async fn delivered_batch(&mut self, events: &[ChannelEvent]) -> Result<(), BoardChannelError> {
        let items = events.iter().map(|event| event.item.clone()).collect();
        let recorded = self.record_delivered(items).await?;
        self.sent.extend(recorded);
        Ok(())
    }

    fn replace_pending(
        &self,
        pending: &mut Vec<ChannelEvent>,
        before: (
            Option<Snapshot>,
            Option<hylla_settings::SettingsChangeToken>,
        ),
        fresh: Vec<ChannelEvent>,
    ) {
        if (self.last, self.eligibility_completed) != before || !fresh.is_empty() {
            *pending = fresh;
        }
    }

    async fn begin(&mut self) -> Result<(), BoardChannelError> {
        self.columns_changed().await?;
        self.look_for_owed().await;
        Ok(())
    }

    /// One poll, with the transport and the time of the owed check supplied by the caller.
    async fn step<F, Fut>(
        &mut self,
        pending: &mut Vec<ChannelEvent>,
        clock: impl FnOnce() -> tokio::time::Instant,
        changed: impl AsyncFnOnce() -> Result<(), ServiceError>,
        send: F,
    ) -> Result<send_slice::Slice, BoardChannelError>
    where
        F: FnMut(&ChannelEvent) -> Fut,
        Fut: std::future::Future<Output = Result<(), ServiceError>>,
    {
        self.mark_connected().await?;
        if self.columns_changed().await? {
            match changed().await {
                Ok(()) => {}
                Err(ServiceError::TransportClosed) => return Ok(send_slice::Slice::Closed),
                Err(other) => return Err(BoardChannelError::Send(other)),
            }
        }
        self.look_for_owed_at(clock).await;
        let before = (self.last, self.eligibility_completed);
        let fresh = self.poll().await?;
        self.replace_pending(pending, before, fresh);
        self.send_slice(pending, send).await
    }

    async fn poll_peer(
        &mut self,
        pending: &mut Vec<ChannelEvent>,
        peer: &Peer<RoleServer>,
    ) -> Result<send_slice::Slice, BoardChannelError> {
        self.step(
            pending,
            tokio::time::Instant::now,
            async || peer.notify_tool_list_changed().await,
            |event| peer.send_notification(event.notification()),
        )
        .await
    }

    /// Polls until the transport closes, which the pinned rmcp reports only
    /// once the session's service loop has ended; the serve then decides how
    /// the session ended. Every other failure is loud.
    ///
    /// A change to the person's columns is sent as a changed tool list, never
    /// as a message: the tools that take a column name them.
    pub(crate) async fn run(mut self, peer: Peer<RoleServer>) -> Result<(), BoardChannelError> {
        self.begin().await?;
        let mut pending = Vec::new();
        loop {
            tokio::time::sleep(self.channel.poll_interval).await;
            let result = self.poll_peer(&mut pending, &peer).await?;
            if result == send_slice::Slice::Closed {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
    use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
    use hylla_work::{
        CursorAdvance, DeclaredColumns, NewCard, NewQuestion, NewWorkNode, WorkLimits,
    };

    use super::*;

    mod cursor_faults;
    mod cursor_poll;
    mod delete_mid_send;
    mod queue;
    mod receipts_pinned;
    mod reveal_once;
    mod send_faults;
    mod question_words_measure {
        include!("question_words_measure.rs");
    }

    fn author(name: &str) -> Author {
        Author::new(name).expect("author")
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn cascade() -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
        cascade
    }

    async fn work(dir: &tempfile::TempDir) -> Arc<WorkGraph> {
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        Arc::new(WorkGraph::open_at(&path, &cascade()).await.expect("open"))
    }

    async fn card(work: &WorkGraph, key: &str, by: &str, to: &[&str]) -> WorkNode {
        let columns = DeclaredColumns::new(["todo"]).expect("columns");
        work.create_card(
            NewCard {
                key: key.to_owned(),
                author: author(by),
                title: format!("Title {key}"),
                column: "todo".to_owned(),
                body: format!("body of {key}"),
                to: names(to),
            },
            &columns,
        )
        .await
        .expect("card")
    }

    async fn comment(
        work: &WorkGraph,
        on: &WorkNode,
        key: &str,
        by: &str,
        to: &[&str],
    ) -> WorkNode {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: key.to_owned(),
                author: author(by),
                body: format!("says {key}"),
                to: names(to),
            },
            &[(WorkEdgeKind::On, on.id.clone())],
        )
        .await
        .expect("comment")
    }

    async fn ask(work: &WorkGraph, on: &WorkNode, key: &str, by: &str, body: &str) -> WorkNode {
        work.ask(
            &on.id,
            NewQuestion {
                key: key.to_owned(),
                author: author(by),
                title: body.lines().next().unwrap_or(body).to_owned(),
                body: body.to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &WorkLimits::resolve(&cascade()).expect("limits"),
            &[],
        )
        .await
        .expect("question")
    }

    #[test]
    fn channel_holds_its_name_until_the_last_clone_drops() {
        let dir = tempfile::tempdir().expect("claim directory");
        let claim =
            hylla_settings::claim_board_name(dir.path(), "guard-reader").expect("initial claim");
        let held = channel(None).holding(claim);
        let clone = held.clone();
        assert!(matches!(
            hylla_settings::claim_board_name(dir.path(), "guard-reader"),
            Err(hylla_settings::BoardNameClaimError::Taken { .. })
        ));
        drop(held);
        assert!(matches!(
            hylla_settings::claim_board_name(dir.path(), "guard-reader"),
            Err(hylla_settings::BoardNameClaimError::Taken { .. })
        ));
        drop(clone);
        let _released = hylla_settings::claim_board_name(dir.path(), "guard-reader")
            .expect("last channel released claim");
    }

    /// Only the live lock on the literal name, spoken as exactly that name, counts.
    /// A serve holding another name's lock, or naming one with no lock, proves
    /// nothing, and a pinned serve is no session.
    #[test]
    fn holds_name_needs_the_lock_and_the_literal_name() {
        let dir = tempfile::tempdir().expect("claim directory");
        let bound = |by: &str, card: Option<&str>, lock: Option<&str>| {
            let channel = BoardChannel::new(
                Duration::from_millis(1),
                author(by),
                card.map(str::to_owned),
            );
            match lock {
                Some(lock) => channel
                    .holding(hylla_settings::claim_board_name(dir.path(), lock).expect("claim")),
                None => channel,
            }
        };
        let holder = bound("orch", None, Some("orch"));
        assert!(holder.holds_name("orch"), "the control");
        assert!(!holder.holds_name("b-x"), "another name");
        drop(holder);
        assert!(!bound("orch", None, None).holds_name("orch"), "no lock");
        assert!(
            !bound("orch", None, Some("b-x")).holds_name("orch"),
            "another name's lock"
        );
        assert!(
            !bound("orch", Some("a-card"), Some("orch")).holds_name("orch"),
            "pinned to a card"
        );
        assert!(
            !bound("b-y", None, Some("b-y")).holds_name("orch"),
            "a name that an alias may make mean the holder is still not the holder's lock"
        );
        assert!(
            !bound("b-y", None, Some("orch")).holds_name("orch"),
            "the holder's lock, spoken for by another name"
        );
    }

    #[test]
    fn speaking_as_replaces_the_receipt_author_and_preserves_the_pin() {
        let original = channel(Some("guard-card"));
        let changed = original.clone().speaking_as(author("reviewer"));
        assert_eq!(changed.author(), &author("reviewer"));
        assert_eq!(original.author(), &author("orchestrator"));
        assert_eq!(changed.card(), Some("guard-card"));
        assert_eq!(changed.poll_interval, original.poll_interval);
    }

    fn channel(card: Option<&str>) -> BoardChannel {
        BoardChannel::new(
            Duration::from_millis(1),
            author("orchestrator"),
            card.map(str::to_owned),
        )
    }

    /// Polls and records each event as handed over, as the serve does after
    /// a send.
    async fn take(watcher: &mut Watcher) -> Vec<ChannelEvent> {
        let events = watcher.poll().await.expect("poll");
        for e in &events {
            watcher.delivered(e).await.expect("delivered");
        }
        events
    }

    async fn polling_settings(dir: &tempfile::TempDir) -> hylla_settings::SettingsDb {
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let settings = hylla_settings::SettingsDb::open(&path)
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        hylla_work::board_columns(&settings)
            .await
            .expect("seed columns");
        settings
            .vocab_column_declare("todo", 99)
            .await
            .expect("test column");
        settings
    }

    /// Declares the shipped queue, its serves looking every `seconds`.
    async fn declare_looks(settings: &hylla_settings::SettingsDb, seconds: u32) {
        let mut queue = hylla_settings::shipped_board_queue().expect("the seed");
        queue.owed_check_seconds = seconds;
        settings
            .setting_set(
                hylla_settings::BOARD_QUEUE_KEY,
                &serde_json::to_value(&queue).expect("json"),
            )
            .await
            .expect("declared");
    }

    /// A row with no offer for `LOOKER`, on a card in a column work is handed out of.
    async fn unoffered(
        work: &WorkGraph,
        settings: &hylla_settings::SettingsDb,
        key: &str,
    ) -> hylla_work::Assignment {
        let mut quiet = hylla_settings::shipped_board_queue().expect("the seed");
        quiet.triggers.clear();
        let column = quiet.eligible_columns[0].clone();
        let on = work
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: author("orch"),
                    title: key.to_owned(),
                    column: column.clone(),
                    body: "body".to_owned(),
                    to: Vec::new(),
                },
                &DeclaredColumns::new([column.as_str()]).expect("columns"),
            )
            .await
            .expect("card");
        let waiting = quiet
            .states
            .iter()
            .find(|state| state.means == hylla_settings::QueueStateMeans::Waiting)
            .expect("declared")
            .name
            .clone();
        let names = settings.board_names().await.expect("names");
        let sight = hylla_work::Sight::new(hylla_work::Reader::Agent, BTreeSet::new());
        let columns = hylla_work::board_columns(settings).await.expect("columns");
        let settled = hylla_work::board_settled(settings).await.expect("settled");
        work.assignment_set(
            hylla_work::AssignmentSet {
                card: on.id.clone(),
                duty: None,
                owner: Some("orch".to_owned()),
                assignee: Some(LOOKER.to_owned()),
                rank: Some(1),
                state: waiting,
                blocked_by: Vec::new(),
                scope: "scope".to_owned(),
                author: author("orch"),
            },
            None,
            hylla_work::QueueRules {
                queue: &quiet,
                sight: &sight,
                names: &names,
                columns: &columns,
                settled: &settled,
            },
            &[LOOKER.to_owned()],
            &WorkLimits::resolve(&cascade()).expect("limits"),
        )
        .await
        .expect("row")
    }

    /// The name the look tests' watcher speaks for.
    const LOOKER: &str = "b-an1";

    fn looking(work: &Arc<WorkGraph>, settings: &hylla_settings::SettingsDb) -> Watcher {
        Watcher::start(
            BoardChannel::new(Duration::from_millis(1), author(LOOKER), None),
            Arc::clone(work),
            Some(settings.clone()),
        )
    }

    /// One tick of the serve, as far as a look goes.
    async fn tick(watcher: &mut Watcher) {
        watcher.columns_changed().await.expect("columns");
        watcher.look_for_owed().await;
    }

    async fn offered(work: &WorkGraph, row: &hylla_work::Assignment) -> bool {
        work.assignment(&row.record.card, None)
            .await
            .expect("read")
            .expect("there")
            .record
            .offer
            .is_some()
    }

    /// A long interval holds a look back on every tick, whatever is owed meanwhile.
    /// A session that has not looked yet looks at once, the control.
    #[tokio::test]
    async fn a_look_stays_silent_under_a_long_interval() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        declare_looks(&settings, 3600).await;
        let mut watcher = looking(&work, &settings);
        tick(&mut watcher).await;
        assert_eq!(watcher.read_calls.owed_looks, 1, "the look at start");

        let row = unoffered(&work, &settings, "work").await;
        for _ in 0..3 {
            tick(&mut watcher).await;
        }
        assert_eq!(
            watcher.read_calls.owed_looks, 1,
            "no look under the interval"
        );
        assert!(!offered(&work, &row).await);

        watcher.owed_looked = None;
        tick(&mut watcher).await;
        assert_eq!(watcher.read_calls.owed_looks, 2, "the control");
        assert!(offered(&work, &row).await);
    }

    /// A tick under the interval reads no settings and no database, however much is
    /// owed: every serve on the machine pays this on every poll. A real look moves the
    /// same counters, the control.
    #[tokio::test]
    async fn a_usual_tick_reads_no_settings_and_no_database() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        declare_looks(&settings, 3600).await;
        let mut watcher = looking(&work, &settings);
        tick(&mut watcher).await;
        let row = unoffered(&work, &settings, "work").await;
        tick(&mut watcher).await;

        let calls = watcher.read_calls;
        let rows = work.reader_payload_row_count();
        let marks = work.reader_high_water_query_count();
        let queries = settings.connection_query_count();
        for _ in 0..3 {
            watcher.look_for_owed().await;
        }
        assert_eq!(watcher.read_calls, calls);
        assert_eq!(work.reader_payload_row_count(), rows, "no row read");
        assert_eq!(work.reader_high_water_query_count(), marks, "no mark read");
        assert_eq!(
            settings.connection_query_count(),
            queries,
            "no setting read"
        );

        watcher.owed_looked = None;
        watcher.look_for_owed().await;
        let rows_after_look = work.reader_payload_row_count();
        assert!(offered(&work, &row).await, "the control told it");
        assert_eq!(watcher.read_calls.owed_looks, calls.owed_looks + 1);
        assert!(rows_after_look > rows, "the control read rows");
        assert!(settings.connection_query_count() > queries, "and settings");
    }

    /// A new interval counts on the tick after the write, on a serve already running,
    /// and each write is read once.
    #[tokio::test]
    async fn a_redeclared_interval_counts_at_once_on_a_running_serve() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        declare_looks(&settings, 3600).await;
        let mut watcher = looking(&work, &settings);
        let start = tokio::time::Instant::now();
        watcher.columns_changed().await.expect("columns");
        watcher.look_for_owed_at(|| start).await;
        assert_eq!(watcher.owed_every, Some(Duration::from_secs(3600)));
        let reads = watcher.read_calls.owed_queue;
        let row = unoffered(&work, &settings, "work").await;

        declare_looks(&settings, 1).await;
        watcher.columns_changed().await.expect("columns");
        watcher.look_for_owed_at(|| start).await;
        assert_eq!(watcher.owed_every, Some(Duration::from_secs(1)));
        assert_eq!(watcher.read_calls.owed_queue, reads + 1);
        watcher.columns_changed().await.expect("columns");
        watcher.look_for_owed_at(|| start).await;
        assert_eq!(
            watcher.read_calls.owed_queue,
            reads + 1,
            "read once per write"
        );

        assert!(!offered(&work, &row).await, "not before the interval");
        let start = start + Duration::from_secs(1);
        watcher.columns_changed().await.expect("columns");
        watcher.look_for_owed_at(|| start).await;
        assert!(offered(&work, &row).await, "the new interval told it");
    }

    /// A queue row that cannot be read is said once per write of settings, not once a
    /// tick, and a row fixed brings looks back on the running serve.
    #[tokio::test]
    async fn a_corrupt_queue_row_is_logged_once_per_settings_write() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let mut corrupt =
            serde_json::to_value(hylla_settings::shipped_board_queue().expect("the seed"))
                .expect("json");
        corrupt
            .as_object_mut()
            .expect("an object")
            .remove("owed_check_seconds");
        let store = async |value: &serde_json::Value| {
            settings
                .setting_set(hylla_settings::BOARD_QUEUE_KEY, value)
                .await
                .expect("stored");
        };
        store(&corrupt).await;
        let mut watcher = looking(&work, &settings);
        for _ in 0..3 {
            tick(&mut watcher).await;
        }
        assert_eq!(watcher.read_calls.owed_refused, 1);
        assert_eq!(watcher.read_calls.owed_queue, 1);
        assert_eq!(watcher.owed_every, None);
        assert_eq!(watcher.read_calls.owed_looks, 0);

        store(&corrupt).await;
        for _ in 0..3 {
            tick(&mut watcher).await;
        }
        assert_eq!(
            watcher.read_calls.owed_refused, 2,
            "said again for a new write"
        );

        declare_looks(&settings, 3600).await;
        tick(&mut watcher).await;
        assert_eq!(watcher.read_calls.owed_refused, 2);
        assert_eq!(watcher.read_calls.owed_looks, 1, "looks are back");
    }

    #[tokio::test]
    async fn retained_replay_is_removed_when_its_column_becomes_private() {
        let dir = tempfile::tempdir().expect("owned fixture");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        card(&work, "pending-private", "developer", &["orchestrator"]).await;
        let mut watcher = Watcher::start(channel(None), work, Some(settings.clone()));
        let mut pending = watcher.poll().await.expect("public");
        assert_eq!(pending.len(), 1);
        settings
            .board_column_set_private("todo", true)
            .await
            .expect("private");
        let before = (watcher.last, watcher.eligibility_completed);
        let fresh = watcher.poll().await.expect("private poll");
        assert!(fresh.is_empty());
        watcher.replace_pending(&mut pending, before, fresh);
        assert!(
            pending.is_empty(),
            "private items must not remain in replay backlog"
        );
    }

    #[tokio::test]
    async fn delivered_batch_has_one_committed_snapshot() {
        let dir = tempfile::tempdir().expect("owned fixture");
        let work = work(&dir).await;
        let on = card(&work, "batch-parent", "developer", &[]).await;
        for index in 0..3 {
            comment(
                &work,
                &on,
                &format!("batch-{index}"),
                "developer",
                &["orchestrator"],
            )
            .await;
        }
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        let events = watcher.poll().await.expect("poll");
        assert_eq!(events.len(), 3);
        let before = work.high_water().await.expect("before");
        let commits = work.cas_commit_count().expect("owned adapter");
        watcher
            .delivered_batch(&events)
            .await
            .expect("delivered batch");
        let after = work.high_water().await.expect("after");
        assert_eq!(
            work.cas_commit_count().expect("owned adapter") - commits,
            1,
            "a delivered batch must commit one real CAS transaction"
        );
        assert_eq!(
            after.value() - before.value(),
            Snapshot::SCALE,
            "a delivered batch must commit once, not once per item"
        );
    }

    #[tokio::test]
    async fn live_items_precede_delivered_only_replay() {
        let dir = tempfile::tempdir().expect("owned fixture");
        let work = work(&dir).await;
        let on = card(&work, "replay-parent", "developer", &[]).await;
        let replay = comment(&work, &on, "old-replay", "developer", &["orchestrator"]).await;
        work.record_receipt(&replay.id, &author("orchestrator"), ReceiptStage::Delivered)
            .await
            .expect("delivered");
        for index in 1..300 {
            let item = comment(
                &work,
                &on,
                &format!("old-replay-{index}"),
                "developer",
                &["orchestrator"],
            )
            .await;
            work.record_receipt(&item.id, &author("orchestrator"), ReceiptStage::Delivered)
                .await
                .expect("delivered");
        }
        let live = comment(&work, &on, "new-live", "developer", &["orchestrator"]).await;
        let mut watcher = Watcher::start(channel(None), work, None);
        let started = std::time::Instant::now();
        let events = watcher.poll().await.expect("poll");
        assert_eq!(events.len(), 301);
        assert_eq!(events[0].item, live.id, "live item must precede replay");
        assert!(
            events.iter().skip(1).any(|event| event.item == replay.id),
            "delivered-only must still replay"
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn recipient_first_poll_is_bounded_on_large_sqlite_board() {
        let dir = tempfile::tempdir().expect("owned fixture");
        let work = work(&dir).await;
        let columns = DeclaredColumns::new(["todo"]).expect("columns");
        let body = "board fixture content ".repeat(4_800);
        let mut pending = Vec::new();
        for index in 0..2_400 {
            let on = work
                .create_card(
                    NewCard {
                        key: format!("large-{index}"),
                        author: author("developer"),
                        title: format!("Large card {index}"),
                        column: "todo".to_owned(),
                        body: body.clone(),
                        to: Vec::new(),
                    },
                    &columns,
                )
                .await
                .expect("fixture card");
            let to = if index < 300 {
                names(&["orchestrator"])
            } else {
                names(&["other-reader"])
            };
            let item = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: format!("large-thread-{index}"),
                        author: author("developer"),
                        body: body.clone(),
                        to,
                    },
                    &[(WorkEdgeKind::On, on.id.clone())],
                )
                .await
                .expect("fixture thread");
            if index < 300 {
                work.record_receipt(&item.id, &author("orchestrator"), ReceiptStage::Delivered)
                    .await
                    .expect("delivered-only fixture receipt");
                pending.push(item.id);
            }
        }
        let path = dir.path().join("work.db");
        let bytes = std::fs::metadata(&path).expect("fixture size").len()
            + std::fs::metadata(dir.path().join("work.db-wal"))
                .map_or(0, |metadata| metadata.len());
        assert!(bytes >= 400_000_000, "fixture must exceed 400 MB: {bytes}");
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        let payload_before = work
            .reader_payload_row_count()
            .expect("owned payload observer");
        let started = std::time::Instant::now();
        let events = watcher.poll().await.expect("first poll");
        let elapsed = started.elapsed();
        let rows = work
            .reader_payload_row_count()
            .expect("owned payload observer")
            - payload_before;
        eprintln!(
            "large SQLite fixture bytes={bytes} first_poll={elapsed:?} payload_rows={rows} due={}",
            events.len()
        );
        eprintln!("large SQLite [head_us, scan_us]={:?}", watcher.stages_us);
        let target = work.node(&pending[0]).await.expect("pending control");
        let card_id = work
            .edges_from(&target.id)
            .await
            .expect("ownership")
            .into_iter()
            .find(|edge| edge.kind == WorkEdgeKind::On)
            .expect("on card")
            .to;
        let on = work.node(&card_id).await.expect("target card");
        let live = comment(&work, &on, "large-live", "developer", &["orchestrator"]).await;
        let delta_started = std::time::Instant::now();
        let delta = watcher.poll().await.expect("delta poll");
        eprintln!(
            "large SQLite delta_tick={:?} due={}",
            delta_started.elapsed(),
            delta.len()
        );
        assert!(delta.iter().any(|event| event.item == live.id));
        let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("corpus");
        let settings = polling_settings(&dir).await;
        let server = crate::HyllaServer::new(crate::ScopeBinding::unrestricted(), Arc::new(corpus))
            .with_notify(hylla_config::NotifyConfig::Disabled)
            .with_work(Arc::into_inner(self::work(&dir).await).expect("sole handle"))
            .with_settings(settings);
        let card_started = std::time::Instant::now();
        let read = server
            .run_card_get(crate::tools::card::CardGetParams {
                card_id: "large-0".to_owned(),
                include_threads: Some(true),
                ..Default::default()
            })
            .await
            .expect("card read");
        eprintln!("large SQLite card_read={:?}", card_started.elapsed());
        assert!(!read.comments.is_empty());
        assert_eq!(events.len(), pending.len());
        assert!(events.iter().all(|event| pending.contains(&event.item)));
        assert!(
            rows <= 1_500,
            "recipient poll hydrated unrelated payloads: {rows}"
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "first poll took {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn polling_gate_first_tick_reads_and_idle_ticks_do_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let on = card(&work, "first", "developer", &["orchestrator"]).await;
        let work_queries = work.reader_high_water_query_count().expect("owned adapter");
        let settings_queries = settings.connection_query_count();
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
        assert!(!watcher.columns_changed().await.expect("first columns"));
        assert_eq!(
            watcher.read_calls.columns, 1,
            "column-read positive control"
        );
        let events = watcher.poll().await.expect("first poll");
        assert_eq!(
            watcher.read_calls.columns, 2,
            "eligibility-read positive control"
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].item, on.id);
        assert!(
            watcher.read_calls.high_water > 0,
            "counter positive control"
        );
        assert!(watcher.read_calls.head > 0, "counter positive control");
        assert!(watcher.read_calls.columns > 0, "counter positive control");
        let first_work = work.reader_high_water_query_count().expect("owned adapter");
        let first_settings = settings.connection_query_count();
        assert!(
            first_work > work_queries,
            "first tick dispatches high-water SQL"
        );
        assert!(
            first_settings > settings_queries,
            "first tick dispatches settings queries"
        );

        watcher.delivered(&events[0]).await.expect("first delivery");
        assert!(watcher.poll().await.expect("receipt feedback").is_empty());
        work.head()
            .await
            .expect("nested high-water positive control");
        let before_work = work.reader_high_water_query_count().expect("owned adapter");
        assert!(
            before_work > first_work,
            "head's nested aggregates reach observer"
        );
        settings
            .vocab_column_list(None)
            .await
            .expect("direct settings positive control");
        let before_settings = settings.connection_query_count();
        assert!(
            before_settings > first_settings,
            "direct queries reach shared observer"
        );
        let before = watcher.read_calls;
        for _ in 0..3 {
            assert!(!watcher.columns_changed().await.expect("idle columns"));
            assert!(watcher.poll().await.expect("idle poll").is_empty());
        }
        assert_eq!(watcher.read_calls, before, "idle must skip real read calls");
        assert_eq!(
            work.reader_high_water_query_count(),
            Some(before_work),
            "idle dispatches no reader high-water aggregates (not an all-SQL claim)"
        );
        assert_eq!(
            settings.connection_query_count(),
            before_settings,
            "idle dispatches no settings connection queries; token SQL is excluded"
        );
    }

    #[tokio::test]
    async fn polling_gate_other_work_connection_is_seen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        assert!(watcher.poll().await.expect("first empty poll").is_empty());
        let before = watcher.read_calls;
        let rival = self::work(&dir).await;
        let on = card(&rival, "external", "developer", &["orchestrator"]).await;
        let events = watcher.poll().await.expect("external write");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].item, on.id);
        assert!(watcher.read_calls.high_water > before.high_water);
        assert!(watcher.read_calls.head > before.head);
    }

    #[tokio::test]
    async fn polling_gate_work_commit_after_sample_is_not_consumed() {
        for idle in [false, true] {
            let dir = tempfile::tempdir().expect("tempdir");
            let work = work(&dir).await;
            let rival = self::work(&dir).await;
            let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
            if idle {
                assert!(watcher.poll().await.expect("prime idle gate").is_empty());
            }
            let sampled = work.data_version().await.expect("sample");
            assert!(sampled.is_some(), "real file reader control");
            let committed = std::cell::OnceCell::new();
            let events = watcher
                .poll_after_sample(|| async {
                    let on = card(&rival, "between", "developer", &["orchestrator"]).await;
                    committed.set(on.id).expect("one commit");
                })
                .await
                .expect("interleaved poll");
            let id = committed.get().expect("hook ran");
            assert_ne!(work.data_version().await.expect("after commit"), sampled);
            assert_eq!(watcher.work_completed, sampled, "retain the pre-read token");
            if idle {
                assert!(
                    events.is_empty(),
                    "the sampled idle tick may defer the commit"
                );
            } else {
                assert_eq!(events.len(), 1);
                assert_eq!(&events[0].item, id);
            }
            let before = watcher.read_calls;
            let next = watcher.poll().await.expect("tick after commit");
            assert!(watcher.read_calls.high_water > before.high_water);
            if idle {
                assert_eq!(next.len(), 1, "the idle gate must not swallow the commit");
                assert_eq!(&next[0].item, id);
            } else {
                assert!(next.is_empty(), "unchanged high-water needs no second scan");
            }
            let stable = watcher.read_calls;
            assert!(watcher.poll().await.expect("stable").is_empty());
            assert_eq!(watcher.read_calls, stable);
        }
    }

    #[tokio::test]
    async fn polling_gate_settings_commit_after_sample_is_not_consumed() {
        for idle in [false, true] {
            let dir = tempfile::tempdir().expect("tempdir");
            let work = work(&dir).await;
            let settings = polling_settings(&dir).await;
            settings
                .board_column_set_private("todo", true)
                .await
                .expect("private");
            let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
            let rival = hylla_settings::SettingsDb::open(&path)
                .await
                .expect("external settings");
            let on = card(&work, "between", "developer", &["orchestrator"]).await;
            let mut watcher =
                Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
            if idle {
                assert!(watcher.poll().await.expect("prime private gate").is_empty());
            }
            let written = work.high_water().await.expect("work mark");
            let sampled = settings.change_token().await.expect("sample");
            let events = watcher
                .poll_after_sample(|| async {
                    rival
                        .board_column_set_private("todo", false)
                        .await
                        .expect("reveal");
                })
                .await
                .expect("interleaved poll");
            assert_ne!(
                settings.change_token().await.expect("after commit"),
                sampled
            );
            assert_eq!(work.high_water().await.expect("unchanged work"), written);
            assert_eq!(watcher.eligibility_completed, Some(sampled));
            if idle {
                assert!(
                    events.is_empty(),
                    "the sampled idle tick may defer the reveal"
                );
            } else {
                assert_eq!(events.len(), 1);
                assert_eq!(events[0].item, on.id);
            }
            let before = watcher.read_calls;
            let next = watcher.poll().await.expect("tick after reveal");
            assert!(
                watcher.read_calls.head > before.head,
                "eligibility must be read again"
            );
            assert_eq!(next.len(), 1);
            assert_eq!(next[0].item, on.id);
            watcher.delivered(&next[0]).await.expect("delivery");
            assert!(watcher.poll().await.expect("receipt feedback").is_empty());
            let stable = watcher.read_calls;
            assert!(watcher.poll().await.expect("stable").is_empty());
            assert_eq!(watcher.read_calls, stable);
        }
    }

    /// A session's heartbeat, its own or another's, rewrites a settings row on
    /// every serve on the machine; it changes nothing a scan reads, so the board
    /// is not read again. A declared delivery change is read again, the control.
    #[tokio::test]
    async fn polling_gate_a_heartbeat_alone_reads_no_board() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let rival = hylla_settings::SettingsDb::open(&path)
            .await
            .expect("another session's settings");
        card(&work, "beat", "developer", &["orchestrator"]).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
        watcher.mark_connected().await.expect("first mark");
        rival
            .board_identity_bind("other-session", "u-other")
            .await
            .expect("another session binds");
        assert_eq!(take(&mut watcher).await.len(), 1, "the card is sent");
        assert!(take(&mut watcher).await.is_empty(), "receipt feedback");
        let settled = watcher.read_calls;
        assert!(take(&mut watcher).await.is_empty());
        assert_eq!(watcher.read_calls, settled, "idle before the heartbeats");

        for beat in 0..2 {
            let before = settings.change_token().await.expect("before");
            watcher.marked = None;
            watcher.mark_connected().await.expect("own heartbeat");
            rival
                .board_identity_bind("other-session", "u-other")
                .await
                .expect("another session's heartbeat");
            assert_ne!(
                settings.change_token().await.expect("after"),
                before,
                "beat {beat}: the heartbeats wrote settings"
            );
            assert!(watcher.poll().await.expect("poll").is_empty());
            assert_eq!(
                watcher.read_calls, settled,
                "beat {beat}: a heartbeat reads no board"
            );
            assert_eq!(
                watcher.eligibility_checked,
                Some(settings.change_token().await.expect("now")),
                "beat {beat}: the next tick compares the sample alone"
            );
        }

        rival
            .board_delivery_set(&hylla_settings::BoardDeliverySettings {
                skip_states: Vec::new(),
                skip_columns: Vec::new(),
            })
            .await
            .expect("a delivery change");
        assert!(watcher.poll().await.expect("control").is_empty());
        assert!(
            watcher.read_calls.head > settled.head,
            "a delivery change is read again"
        );
    }

    /// A write that lands between the sample and the scan, and is undone before
    /// the next tick, leaves the rows as they were; the scan may have seen the
    /// middle state, so the next tick scans again.
    #[tokio::test]
    async fn polling_gate_rows_written_and_restored_during_a_scan_are_read_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let rival = hylla_settings::SettingsDb::open(&path)
            .await
            .expect("external settings");
        card(&work, "middle", "developer", &["orchestrator"]).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
        assert_eq!(take(&mut watcher).await.len(), 1, "the card is sent");
        assert!(take(&mut watcher).await.is_empty(), "receipt feedback");
        let rows = settings.board_delivery_token().await.expect("rows");
        // A work write, so the interleaved tick scans rather than stopping at
        // its sample.
        card(&work, "moves-work", "developer", &[]).await;
        let scans = watcher.read_calls.head;
        assert!(
            watcher
                .poll_after_sample(|| async {
                    rival
                        .board_column_set_private("todo", true)
                        .await
                        .expect("hide");
                    rival
                        .board_column_set_private("todo", false)
                        .await
                        .expect("reveal");
                })
                .await
                .expect("interleaved poll")
                .is_empty()
        );
        assert!(
            watcher.read_calls.head > scans,
            "the interleaved tick scanned"
        );
        assert_eq!(
            settings.board_delivery_token().await.expect("restored"),
            rows,
            "the rows came back"
        );
        let before = watcher.read_calls;
        assert!(watcher.poll().await.expect("next tick").is_empty());
        assert!(
            watcher.read_calls.head > before.head,
            "a write during the last scan is scanned again"
        );
        let stable = watcher.read_calls;
        assert!(watcher.poll().await.expect("stable").is_empty());
        assert_eq!(watcher.read_calls, stable);
    }

    /// A column turned private after a scan read the board's rows hides its
    /// card from that scan: no key, no title, no text is handed over, then or
    /// on the next tick. The same scan with no change hands the card over.
    #[tokio::test]
    async fn polling_gate_a_column_made_private_after_the_rows_were_read_hides_its_card() {
        for hide in [false, true] {
            let dir = tempfile::tempdir().expect("tempdir");
            let work = work(&dir).await;
            let settings = polling_settings(&dir).await;
            let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
            let rival = hylla_settings::SettingsDb::open(&path)
                .await
                .expect("external settings");
            let on = card(&work, "hush", "developer", &["orchestrator"]).await;
            let mut watcher =
                Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
            let ran = std::cell::Cell::new(false);
            let (ran_at, rival_at) = (&ran, &rival);
            let events = watcher
                .poll_between(
                    || std::future::ready(()),
                    |stage| async move {
                        if stage != recipient_read::ScanStage::PlacesRead {
                            return;
                        }
                        ran_at.set(true);
                        if hide {
                            rival_at
                                .board_column_set_private("todo", true)
                                .await
                                .expect("hide");
                        }
                    },
                )
                .await
                .expect("interleaved poll");
            assert!(ran.get(), "hide {hide}: the scan reached its second read");
            let names_it = |events: &[ChannelEvent]| {
                events.iter().any(|e| {
                    e.item == on.id || e.meta["card_id"] == "hush" || e.content.contains("hush")
                })
            };
            if hide {
                assert!(!names_it(&events), "a private card was sent: {events:?}");
                let next = take(&mut watcher).await;
                assert!(!names_it(&next), "a private card was sent: {next:?}");
            } else {
                assert_eq!(events.len(), 1, "the control: {events:?}");
                assert_eq!(events[0].item, on.id);
                assert_eq!(events[0].meta["card_id"], "hush");
                assert!(events[0].content.contains("hush"), "{events:?}");
            }
        }
    }

    /// A column changed after a scan read the person's columns, and before it
    /// handed anything over, makes the scan hand over nothing. The next tick
    /// reads again under the new columns: a card whose column turned private
    /// never goes, and a card in a column that stayed open goes then, so the
    /// round held back loses nothing.
    #[tokio::test]
    async fn polling_gate_columns_changed_after_they_were_read_hold_the_round_back() {
        for (column, hidden) in [("todo", true), ("done", false)] {
            let dir = tempfile::tempdir().expect("tempdir");
            let work = work(&dir).await;
            let settings = polling_settings(&dir).await;
            let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
            let rival = hylla_settings::SettingsDb::open(&path)
                .await
                .expect("external settings");
            let on = card(&work, "hush", "developer", &["orchestrator"]).await;
            let mut watcher =
                Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
            let ran = std::cell::Cell::new(false);
            let (ran_at, rival_at) = (&ran, &rival);
            let events = watcher
                .poll_between(
                    || std::future::ready(()),
                    |stage| async move {
                        if stage != recipient_read::ScanStage::ColumnsRead {
                            return;
                        }
                        ran_at.set(true);
                        rival_at
                            .board_column_set_private(column, true)
                            .await
                            .expect("private");
                    },
                )
                .await
                .expect("interleaved poll");
            assert!(ran.get(), "{column}: the scan read its columns");
            assert!(
                events.is_empty(),
                "{column}: the round went out: {events:?}"
            );
            let next = take(&mut watcher).await;
            if hidden {
                assert!(
                    next.iter().all(|e| e.item != on.id
                        && e.meta["card_id"] != "hush"
                        && !e.content.contains("hush")),
                    "a private card was sent: {next:?}"
                );
            } else {
                assert_eq!(next.len(), 1, "the round is picked up: {next:?}");
                assert_eq!(next[0].item, on.id);
            }
        }
    }

    #[tokio::test]
    async fn polling_gate_own_work_write_and_receipt_feedback_do_not_duplicate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        assert!(take(&mut watcher).await.is_empty());
        let on = card(&work, "own-write", "developer", &["orchestrator"]).await;
        let events = take(&mut watcher).await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].item, on.id);
        assert!(take(&mut watcher).await.is_empty(), "receipt feedback");
        let before = watcher.read_calls;
        assert!(take(&mut watcher).await.is_empty(), "stable after receipt");
        assert_eq!(watcher.read_calls, before);
    }

    #[tokio::test]
    async fn polling_gate_supplied_storage_keeps_high_water_fallback() {
        let dir = tempfile::tempdir().expect("tempdir");
        for file in [false, true] {
            let storage = if file {
                hylla_storage_sqlite::SqliteStorage::open_local_as(
                    dir.path().join("custom.db"),
                    hylla_storage_sqlite::StoreRole::Work,
                )
                .await
                .expect("file storage")
            } else {
                hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
                    hylla_storage_sqlite::StoreRole::Work,
                )
                .await
                .expect("memory storage")
            };
            let work = Arc::new(
                WorkGraph::from_storage(Arc::new(storage))
                    .await
                    .expect("graph"),
            );
            assert_eq!(work.data_version().await.expect("no reader token"), None);
            let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
            assert!(watcher.poll().await.expect("first poll").is_empty());
            let before = watcher.read_calls;
            assert!(watcher.poll().await.expect("idle fallback").is_empty());
            assert_eq!(watcher.read_calls.high_water, before.high_water + 1);
            assert_eq!(watcher.read_calls.head, before.head);
            let on = card(&work, "fallback", "developer", &["orchestrator"]).await;
            let events = watcher.poll().await.expect("fallback write");
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].item, on.id);
        }
    }

    #[tokio::test]
    async fn polling_gate_settings_tokens_detect_aba_on_shared_and_external_handles() {
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = polling_settings(&dir).await;
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let external = hylla_settings::SettingsDb::open(&path)
            .await
            .expect("external");
        for writer in [settings.clone(), external] {
            let before = settings.change_token().await.expect("before");
            writer
                .vocab_column_set_label("todo", Some("temporary"))
                .await
                .expect("A to B");
            writer
                .vocab_column_set_label("todo", None)
                .await
                .expect("B to A");
            let after = settings.change_token().await.expect("after");
            assert_ne!(
                before, after,
                "restoring content still invalidates a sample"
            );
            assert_eq!(after, settings.change_token().await.expect("stable"));
        }
    }

    #[tokio::test]
    async fn polling_gate_failed_eligibility_read_does_not_consume_tokens() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
        assert!(watcher.poll().await.expect("initial").is_empty());
        let last = watcher.last;
        let work_completed = watcher.work_completed;
        let eligibility_completed = watcher.eligibility_completed;
        card(&work, "after-failure", "developer", &["orchestrator"]).await;
        settings
            .setting_set(
                hylla_settings::BOARD_ALIASES_KEY,
                &serde_json::json!({"aliases": 42}),
            )
            .await
            .expect("malformed declaration");
        for _ in 0..2 {
            assert!(watcher.poll().await.is_err());
            assert_eq!(watcher.last, last);
            assert_eq!(watcher.work_completed, work_completed);
            assert_eq!(watcher.eligibility_completed, eligibility_completed);
        }
        settings
            .board_aliases_set(
                &dir.path().join("board-sessions"),
                &hylla_settings::BoardAliases::default(),
            )
            .await
            .expect("repair");
        assert_eq!(watcher.poll().await.expect("retry after repair").len(), 1);
    }

    #[tokio::test]
    async fn polling_gate_settings_only_alias_change_reconsiders_pending_work() {
        for external in [false, true] {
            let dir = tempfile::tempdir().expect("tempdir");
            let work = work(&dir).await;
            let settings = polling_settings(&dir).await;
            let on = card(&work, "alias", "developer", &["new-alias"]).await;
            let mut watcher =
                Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
            assert!(!watcher.columns_changed().await.expect("first columns"));
            assert!(watcher.poll().await.expect("not addressed yet").is_empty());
            let written = work.high_water().await.expect("before");
            let writer = if external {
                let path =
                    Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
                hylla_settings::SettingsDb::open(&path)
                    .await
                    .expect("other connection")
            } else {
                settings.clone()
            };
            writer
                .board_aliases_set(
                    &dir.path().join("board-sessions"),
                    &hylla_settings::BoardAliases {
                        aliases: [("new-alias".to_owned(), "orchestrator".to_owned())].into(),
                    },
                )
                .await
                .expect("alias write");
            assert_eq!(work.high_water().await.expect("after"), written);
            assert!(
                !watcher.columns_changed().await.expect("same columns"),
                "aliases do not change tools"
            );
            let events = watcher.poll().await.expect("settings-only change");
            assert_eq!(events.len(), 1, "external={external}: {events:?}");
            assert_eq!(events[0].item, on.id);
        }
    }

    /// An alias declared under two running serves makes one session of them, and each
    /// keeps its own record of what it sent. So the serve of the older name offers a line
    /// the other has delivered and no one has acknowledged, marked as sent again, until
    /// that serve next marks its name and ends. This holds that limit where a change to
    /// it would show: a line can reach the two serves once each.
    #[tokio::test]
    async fn an_alias_under_two_running_serves_offers_an_unread_line_to_both() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let on = card(&work, "shared", "developer", &["b-new"]).await;
        let serving = |name: &str| {
            Watcher::start(
                BoardChannel::new(Duration::from_millis(1), author(name), None),
                Arc::clone(&work),
                Some(settings.clone()),
            )
        };
        let (mut older, mut newer) = (serving("b-old"), serving("b-new"));
        assert!(take(&mut older).await.is_empty(), "control: not its name");
        let first = take(&mut newer).await;
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0].item, on.id);
        assert!(!first[0].replay, "{first:?}");

        settings
            .board_aliases_set(
                &dir.path().join("board-sessions"),
                &hylla_settings::BoardAliases {
                    aliases: [("b-old".to_owned(), "b-new".to_owned())].into(),
                },
            )
            .await
            .expect("alias write");
        let second = take(&mut older).await;
        assert_eq!(second.len(), 1, "{second:?}");
        assert_eq!(second[0].item, on.id);
        assert!(second[0].replay, "says it was sent before: {second:?}");
        assert!(
            take(&mut newer).await.is_empty(),
            "within one serve an item goes once"
        );
    }

    #[tokio::test]
    async fn polling_gate_unchanged_settings_content_does_not_change_tools() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let mut watcher = Watcher::start(channel(None), work, Some(settings.clone()));
        assert!(!watcher.columns_changed().await.expect("first columns"));
        let columns = hylla_work::board_columns(&settings).await.expect("columns");
        let column = columns
            .list()
            .iter()
            .find(|c| c.name == "todo")
            .expect("todo");
        settings
            .vocab_column_set_label("todo", column.label.as_deref())
            .await
            .expect("same content write");
        assert!(!watcher.columns_changed().await.expect("same content"));
        settings
            .vocab_column_set_label("todo", Some("Next tasks"))
            .await
            .expect("changed content");
        assert!(
            watcher
                .columns_changed()
                .await
                .expect("changed content positive control")
        );
        assert!(
            !watcher
                .columns_changed()
                .await
                .expect("stable after change")
        );
    }

    #[tokio::test]
    async fn polling_gate_settings_only_private_change_reconsiders_pending_work() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        settings
            .board_column_set_private("todo", true)
            .await
            .expect("private column");
        let on = card(&work, "private", "developer", &["orchestrator"]).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
        assert!(!watcher.columns_changed().await.expect("first columns"));
        assert!(watcher.poll().await.expect("private").is_empty());
        let written = work.high_water().await.expect("before");
        settings
            .board_column_set_private("todo", false)
            .await
            .expect("public column");
        assert_eq!(work.high_water().await.expect("after"), written);
        assert!(watcher.columns_changed().await.expect("column change"));
        let events = watcher.poll().await.expect("newly public");
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].item, on.id);
    }

    #[tokio::test]
    async fn polling_gate_external_privacy_changes_leave_work_mark_unchanged() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let external = hylla_settings::SettingsDb::open(&path)
            .await
            .expect("external settings");
        let on = card(&work, "privacy", "developer", &["orchestrator"]).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        assert!(!watcher.columns_changed().await.expect("initial columns"));
        let first = watcher.poll().await.expect("public control");
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].item, on.id);
        let written = work.high_water().await.expect("work mark");
        for private in [true, false] {
            external
                .board_column_set_private("todo", private)
                .await
                .expect("external privacy change");
            assert_eq!(work.high_water().await.expect("work after change"), written);
            assert!(watcher.columns_changed().await.expect("tool list change"));
            let before = watcher.read_calls;
            let events = watcher.poll().await.expect("eligibility change");
            assert!(watcher.read_calls.head > before.head);
            if private {
                assert!(
                    events.is_empty(),
                    "a pending public item must now be withheld"
                );
            } else {
                assert_eq!(
                    events.len(),
                    1,
                    "the same pending item becomes eligible again"
                );
                assert_eq!(events[0].item, on.id);
            }
            let stable = watcher.read_calls;
            assert!(watcher.poll().await.expect("stable privacy").is_empty());
            assert_eq!(watcher.read_calls, stable);
        }
    }

    #[tokio::test]
    async fn self_authored_malformed_recipients_fail_loud() {
        for to in [
            serde_json::json!(["orchestrator", 42]),
            serde_json::json!(["orchestrator", " padded"]),
            serde_json::json!(["orchestrator", "orchestrator"]),
        ] {
            let dir = tempfile::tempdir().expect("tempdir");
            let work = work(&dir).await;
            let on = card(&work, "self-malformed", "orchestrator", &["orchestrator"]).await;
            let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
            assert!(
                watcher
                    .poll()
                    .await
                    .expect("valid self omission")
                    .is_empty()
            );
            let scope = hylla_model::Scope::Artifact(
                hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
            );
            let mut row = work.storage().get_node(&scope, &on.id).await.expect("row");
            let mut payload: serde_json::Value =
                serde_json::from_str(row.core.content.as_deref().expect("payload")).expect("json");
            payload["to"] = to;
            row.core.content = Some(payload.to_string());
            row.version = hylla_model::SnapshotWindow::open(
                Snapshot::committed(
                    work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1,
                )
                .expect("next"),
            );
            work.storage()
                .apply(hylla_model::ChangeSet {
                    scope,
                    nodes: vec![row],
                    edges: Vec::new(),
                    evict_file_paths: Vec::new(),
                })
                .await
                .expect("malformed successor");
            assert!(matches!(watcher.poll().await,
                Err(BoardChannelError::Work(WorkError::Corrupt { id, .. })) if id == on.id
            ));
        }
    }

    #[tokio::test]
    async fn compact_validation_preserves_payload_decoder_failures() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "projection-parity", "developer", &["orchestrator"]).await;
        let scope = hylla_model::Scope::Artifact(
            hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
        );
        let original = work.storage().get_node(&scope, &on.id).await.expect("row");
        let raw = original.core.content.as_deref().expect("payload");
        let payload: serde_json::Value = serde_json::from_str(raw).expect("json");
        let mut cases = Vec::new();
        for (field, value) in [
            ("body", serde_json::json!(null)),
            ("body", serde_json::json!(42)),
            ("title", serde_json::json!(42)),
            ("uuid", serde_json::json!("invalid")),
            ("refs", serde_json::json!([42])),
            ("links", serde_json::json!([42])),
            (
                "receipt",
                serde_json::json!({"to":"other", "stage":"received", "at":"bad"}),
            ),
        ] {
            let mut changed = payload.clone();
            changed[field] = value;
            cases.push(changed.to_string());
        }
        let mut missing = payload.clone();
        missing.as_object_mut().expect("object").remove("body");
        cases.push(missing.to_string());
        for key in ["author", "body", "title"] {
            cases.push(format!(
                "{},\"{key}\":\"duplicate\"}}",
                &raw[..raw.len() - 1]
            ));
        }
        cases.push("{invalid".into());
        cases.push(raw.replace("developer", r#"bad\q"#));
        for content in cases {
            let mut row = original.clone();
            row.core.content = Some(content);
            let at = Snapshot::committed(
                work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1,
            )
            .expect("next");
            row.version = hylla_model::SnapshotWindow::open(at);
            work.storage()
                .apply(hylla_model::ChangeSet {
                    scope: scope.clone(),
                    nodes: vec![row],
                    edges: Vec::new(),
                    evict_file_paths: Vec::new(),
                })
                .await
                .expect("fixture successor");
            let full = work.head_at(at).await.expect("full view");
            assert!(
                matches!(full.node(&on.id), Err(WorkError::Corrupt { .. })),
                "original must fail decoder"
            );
            assert!(
                work.recipient_ids_at(&names(&["orchestrator"]), at)
                    .await
                    .is_err(),
                "compact route must not repair invalid payload"
            );
        }
    }

    #[tokio::test]
    async fn polling_gate_due_events_failure_keeps_completed_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let on = card(&work, "malformed", "developer", &["orchestrator"]).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        assert_eq!(watcher.poll().await.expect("valid control").len(), 1);
        let completed = (
            watcher.last,
            watcher.work_completed,
            watcher.eligibility_completed,
            watcher.rows_read,
        );
        let scope = hylla_model::Scope::Artifact(
            hylla_model::ArtifactRef::new("hylla.work", "main").expect("artifact"),
        );
        let original = work
            .storage()
            .get_node(&scope, &on.id)
            .await
            .expect("raw row");
        let mut malformed = original.clone();
        malformed.core.content = Some("{\"author\":42}".to_owned());
        let next = work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1;
        malformed.version =
            hylla_model::SnapshotWindow::open(Snapshot::committed(next).expect("next snapshot"));
        work.storage()
            .apply(hylla_model::ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![malformed],
                edges: Vec::new(),
            })
            .await
            .expect("malformed work payload through real storage");
        let mut head = work.head().await.expect("head reads undecoded rows");
        assert!(matches!(
            due_events(&mut head, &watcher.channel, &names(&["orchestrator"]), &watcher.sent, &BTreeSet::new(), &DecisionsAhead::default()).await,
            Err(WorkError::Corrupt { id, .. }) if id == on.id
        ));
        for _ in 0..2 {
            let before = watcher.read_calls;
            assert!(matches!(
                watcher.poll().await,
                Err(BoardChannelError::Work(WorkError::Corrupt { id, .. })) if id == on.id
            ));
            assert!(
                watcher.read_calls.head > before.head,
                "each failed scan is retried"
            );
            assert_eq!(
                (
                    watcher.last,
                    watcher.work_completed,
                    watcher.eligibility_completed,
                    watcher.rows_read
                ),
                completed,
            );
            assert!(watcher.sent.is_empty());
        }
        let mut repaired = original;
        repaired.version = hylla_model::SnapshotWindow::open(
            Snapshot::committed(next + 1).expect("repair snapshot"),
        );
        work.storage()
            .apply(hylla_model::ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![repaired],
                edges: Vec::new(),
            })
            .await
            .expect("repair payload through real storage");
        let events = watcher.poll().await.expect("retry after repair");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].item, on.id);
    }

    /// Exactly what the rule names goes out: an item addressed to the
    /// channel's author, written by someone else, on the pinned card. Nothing
    /// is marked seen at start, so what was written before goes out on the
    /// first poll.
    #[tokio::test]
    async fn only_items_addressed_to_the_author_by_someone_else_are_sent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let mine = card(&work, "c1", "developer", &["orchestrator"]).await;
        let elsewhere = card(&work, "c2", "developer", &["orchestrator"]).await;
        let before = comment(&work, &mine, "before", "developer", &["orchestrator"]).await;
        comment(&work, &mine, "to-builder", "developer", &["builder"]).await;
        comment(&work, &mine, "own", "orchestrator", &["orchestrator"]).await;
        comment(&work, &mine, "no-one", "developer", &[]).await;
        comment(
            &work,
            &elsewhere,
            "other-card",
            "developer",
            &["orchestrator"],
        )
        .await;

        let mut watcher = Watcher::start(channel(Some("c1")), Arc::clone(&work), None);
        let events = take(&mut watcher).await;
        let items: Vec<&str> = events.iter().map(|e| e.meta["item_id"].as_str()).collect();
        assert_eq!(
            items,
            vec![mine.id.as_str(), before.id.as_str()],
            "the pinned card and its addressed comment, oldest first: {events:?}"
        );
        assert_eq!(events[0].meta["kind"], "card");
        assert_eq!(
            events[0].content,
            "developer made card c1: Title c1\nbody of c1"
        );
        assert_eq!(events[1].meta["kind"], "comment");
        assert_eq!(
            events[1].content,
            "developer commented on c1 \"Title c1\":\nsays before"
        );
        assert_eq!(events[1].meta["card_id"], "c1");
        assert_eq!(events[1].meta["to"], "orchestrator");

        let after = comment(
            &work,
            &mine,
            "after",
            "developer",
            &["orchestrator", "builder"],
        )
        .await;
        let events = take(&mut watcher).await;
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].meta["item_id"], after.id.to_string());
        assert_eq!(events[0].meta["to"], "orchestrator,builder");
        assert!(
            take(&mut watcher).await.is_empty(),
            "never twice in one session"
        );
    }

    #[tokio::test]
    async fn reserved_system_name_cannot_be_a_board_channel() {
        let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
        for (name, allowed) in [("system", false), ("system-helper", true)] {
            assert_eq!(
                board_name(&settings, &author(name)).await.is_ok(),
                allowed,
                "{name}"
            );
        }
    }

    /// Old names are aliases of one identity: an item addressed to
    /// `orchestrator` or `hylla-main` reaches the channel bound to `orch`,
    /// one already received under an old name is not offered again, and
    /// orch's own writes under an old name never come back to it.
    #[tokio::test]
    async fn an_item_addressed_to_an_alias_reaches_its_identity() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .seed_default_board_aliases()
            .await
            .expect("aliases");
        let on = card(&work, "c1", "developer", &["orch"]).await;
        let old = comment(&work, &on, "old", "developer", &["orchestrator"]).await;
        let older = comment(&work, &on, "older", "developer", &["hylla-main"]).await;
        let done = comment(&work, &on, "done", "developer", &["orchestrator"]).await;
        work.record_receipt(&done.id, &author("orchestrator"), ReceiptStage::Received)
            .await
            .expect("received under the old name");
        comment(&work, &on, "own", "orchestrator", &["orch"]).await;
        comment(&work, &on, "planner", "developer", &["planner"]).await;

        let channel = BoardChannel::new(Duration::from_millis(1), author("orch"), None);
        let mut watcher = Watcher::start(channel, Arc::clone(&work), Some(settings));
        let items: BTreeSet<String> = take(&mut watcher)
            .await
            .iter()
            .map(|e| e.meta["item_id"].clone())
            .collect();
        let expected: BTreeSet<String> = [&on.id, &old.id, &older.id]
            .into_iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(items, expected);
    }

    #[tokio::test]
    async fn answered_question_event_batch_cost_is_measured() {
        let limits = WorkLimits::resolve(&cascade()).unwrap();
        for changed in [0, 10, 100] {
            let dir = tempfile::tempdir().unwrap();
            let work = work(&dir).await;
            let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
            for i in 0..500 {
                let on = card(&work, &format!("event-scale-{i}"), "orchestrator", &[]).await;
                if i >= 200 {
                    continue;
                }
                let question = work
                    .ask_about_card(&on, author("orchestrator"), &limits, None)
                    .await
                    .unwrap();
                if i >= changed {
                    hylla_work::Board::new(&work, &settings)
                        .edit(
                            &on,
                            &author("orchestrator"),
                            None,
                            Some("Edited words".into()),
                            &limits,
                        )
                        .await
                        .unwrap();
                }
                work.answer(&question, author("reviewer"), "yes")
                    .await
                    .unwrap();
                if i < changed {
                    hylla_work::Board::new(&work, &settings)
                        .edit(
                            &on,
                            &author("orchestrator"),
                            None,
                            Some("Edited words".into()),
                            &limits,
                        )
                        .await
                        .unwrap();
                }
            }
            let head = work.head().await.unwrap();
            let mut samples = Vec::new();
            for _ in 0..9 {
                let mut view = head.clone();
                let start = std::time::Instant::now();
                let events = due_events(
                    &mut view,
                    &channel(None),
                    &names(&["orchestrator"]),
                    &HashSet::new(),
                    &BTreeSet::new(),
                    &DecisionsAhead::default(),
                )
                .await
                .unwrap();
                samples.push(start.elapsed().as_secs_f64() * 1000.0);
                assert_eq!(
                    events
                        .iter()
                        .filter(|event| event.content.contains("reviewer answered:"))
                        .count(),
                    200
                );
            }
            samples.sort_by(f64::total_cmp);
            eprintln!(
                "ANSWER_EVENT_BATCH cards=500 answered=200 changed={changed} samples=9 mean_ms={:.3} median_ms={:.3} min_ms={:.3} max_ms={:.3}",
                samples.iter().sum::<f64>() / 9.0,
                samples[4],
                samples[0],
                samples[8]
            );
        }
    }

    // Agents read current words until the sight check on answer-time words
    // lands, so this also waits on card srcauth-merge-question-words-leak-2026-11-05.
    #[tokio::test]
    #[ignore = "turn back on and fix once the feature is built; card cardtwice-channel-missing-answer-pin-2026-11-04"]
    async fn recipient_replay_keeps_automatic_question_words_before_an_unaddressed_answer() {
        let dir = tempfile::tempdir().unwrap();
        let work = work(&dir).await;
        let on = card(&work, "replay-answer-pin", "asker", &[]).await;
        let question = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Question,
                    key: "replay-answer-pin-question".into(),
                    author: author("asker"),
                    body: on.body.clone(),
                    to: names(&["orchestrator", "other-reader"]),
                },
                &[
                    (WorkEdgeKind::On, on.id.clone()),
                    (WorkEdgeKind::CausedBy, on.id.clone()),
                ],
            )
            .await
            .unwrap();
        let limits = WorkLimits::resolve(&cascade()).unwrap();
        let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
        let edited = hylla_work::Board::new(&work, &settings)
            .edit(
                &on,
                &author("asker"),
                None,
                Some("Before answer words".into()),
                &limits,
            )
            .await
            .unwrap();
        let mut first = Watcher::start(channel(None), Arc::clone(&work), None);
        let open = take(&mut first).await;
        let shown = open.iter().find(|event| event.item == question.id).unwrap();
        assert!(
            shown.content.contains("Before answer words"),
            "{}",
            shown.content
        );
        let answer = work
            .answer(&question, author("reviewer"), "Unaddressed answer content")
            .await
            .unwrap();
        assert!(!answer.to.iter().any(|name| name == "orchestrator"));
        hylla_work::Board::new(&work, &settings)
            .edit(
                &edited,
                &author("asker"),
                None,
                Some("After answer words".into()),
                &limits,
            )
            .await
            .unwrap();
        let mut replay = Watcher::start(channel(None), Arc::clone(&work), None);
        let events = take(&mut replay).await;
        assert!(!events.iter().any(|event| event.item == answer.id));
        assert!(
            events
                .iter()
                .all(|event| !event.content.contains("Unaddressed answer content"))
        );
        let shown = events
            .iter()
            .find(|event| event.item == question.id)
            .unwrap();
        assert!(shown.replay);
        assert!(
            shown.content.contains("Before answer words"),
            "{}",
            shown.content
        );
        assert!(
            !shown.content.contains("After answer words"),
            "{}",
            shown.content
        );
    }

    /// Public answer-time words remain authoritative after later public edits.
    #[tokio::test]
    async fn automatic_question_events_preserve_public_answer_time_words() {
        let dir = tempfile::tempdir().unwrap();
        let work = work(&dir).await;
        let on = card(&work, "automatic-words", "orchestrator", &[]).await;
        let limits = WorkLimits::resolve(&cascade()).unwrap();
        let question = work
            .ask_about_card(&on, author("orchestrator"), &limits, None)
            .await
            .unwrap();
        let settings = hylla_settings::SettingsDb::open_in_memory().await.unwrap();
        let edited = hylla_work::Board::new(&work, &settings)
            .edit(
                &on,
                &author("orchestrator"),
                Some("Current choice".into()),
                Some("Current words".into()),
                &limits,
            )
            .await
            .unwrap();
        let head = work.head().await.unwrap();
        let sight = Sight::new(Reader::Agent, Default::default());
        let shown = event(
            &head,
            &sight,
            &question,
            "",
            &edited,
            "automatic-words",
            "Current choice",
            true,
            0,
            None,
        )
        .await
        .unwrap();
        assert!(shown.content.contains("Current words"), "{}", shown.content);
        assert!(
            !shown.content.contains("body of automatic-words"),
            "{}",
            shown.content
        );
        let answer = work
            .answer(&question, author("reviewer"), "yes")
            .await
            .unwrap();
        let later = hylla_work::Board::new(&work, &settings)
            .edit(
                &edited,
                &author("orchestrator"),
                Some("Later choice".into()),
                None,
                &limits,
            )
            .await
            .unwrap();
        let head = work.head().await.unwrap();
        let shown = event(
            &head,
            &sight,
            &answer,
            "",
            &later,
            "automatic-words",
            "Later choice",
            false,
            0,
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            shown.content,
            "reviewer answered: Current choice\nCurrent words\nyes"
        );
    }

    /// An answer goes to its asker by default, so it reaches the asker as an
    /// answer event; a follow-up to the asker's question arrives as one too.
    #[tokio::test]
    async fn answers_and_follow_ups_reach_the_asker() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "c1", "orchestrator", &[]).await;
        let mine = ask(&work, &on, "q-mine", "orchestrator", "mine?\nmore").await;
        let theirs = ask(&work, &on, "q-theirs", "someone", "theirs?").await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        assert!(take(&mut watcher).await.is_empty(), "nothing addressed yet");

        let answer = work
            .answer(&mine, author("evan"), "yes\nbecause")
            .await
            .expect("answer");
        work.answer(&theirs, author("evan"), "no")
            .await
            .expect("answer");
        let follow_up = work
            .follow_up(
                &mine.id,
                NewQuestion {
                    key: "q-follow".to_owned(),
                    author: author("evan"),
                    title: "which one?".to_owned(),
                    body: "which one?".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                &WorkLimits::resolve(&cascade()).expect("limits"),
                &[],
            )
            .await
            .expect("follow-up");

        let events = take(&mut watcher).await;
        assert_eq!(events.len(), 2, "{events:?}");
        let answered = events
            .iter()
            .find(|e| e.meta["kind"] == "answer")
            .expect("answer event");
        assert_eq!(answered.content, "evan answered: mine?\nyes\nbecause");
        assert_eq!(answered.meta["question_id"], mine.id.to_string());
        assert_eq!(answered.meta["answer_id"], answer.id.to_string());
        assert_eq!(answered.meta["item_id"], answer.id.to_string());
        let followed = events
            .iter()
            .find(|e| e.meta["kind"] == "follow_up")
            .expect("follow-up event");
        assert_eq!(
            followed.content,
            "evan asked a follow-up on: mine?\nwhich one?"
        );
        assert_eq!(followed.meta["follow_up_id"], follow_up.id.to_string());
    }

    /// A delivered item that was never acknowledged is offered to the next
    /// session, marked as sent again; an acknowledged one never is.
    #[tokio::test]
    async fn an_unacknowledged_item_is_offered_again_and_an_acknowledged_one_is_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "c1", "orchestrator", &[]).await;
        let read = comment(&work, &on, "read", "developer", &["orchestrator"]).await;
        let unread = comment(&work, &on, "unread", "developer", &["orchestrator"]).await;

        let mut first = Watcher::start(channel(None), Arc::clone(&work), None);
        assert_eq!(take(&mut first).await.len(), 2);
        work.record_receipt(&read.id, &author("orchestrator"), ReceiptStage::Received)
            .await
            .expect("ack");

        let mut second = Watcher::start(channel(None), Arc::clone(&work), None);
        let events = take(&mut second).await;
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].meta["item_id"], unread.id.to_string());
        assert_eq!(
            events[0].content,
            format!("developer commented on c1 \"Title c1\": {SENT_AGAIN}\nsays unread")
        );
    }

    /// The event carries the reply whole, every line of it, so the session
    /// acts on it without reading the board, and names any files on it.
    #[tokio::test]
    async fn an_item_arrives_whole_and_names_its_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "c1", "orchestrator", &[]).await;
        let long = "Go with the second.\n\nWhy:\n- it keeps the pin\n- it is smaller\n\nThen push.";
        let said = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "long".to_owned(),
                    author: author("developer"),
                    body: long.to_owned(),
                    to: names(&["orchestrator"]),
                },
                &[(WorkEdgeKind::On, on.id.clone())],
            )
            .await
            .expect("comment");
        let shot = files.path().join("shot.png");
        std::fs::write(&shot, b"\x89PNG\r\n\x1a\nx").expect("write");
        let policy =
            hylla_work::AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
        for _ in 0..2 {
            let file = hylla_work::AttachmentFile::probe(&shot, None, &policy).expect("probe");
            work.attach(&said.id, author("developer"), file)
                .await
                .expect("attach");
        }

        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        let events = take(&mut watcher).await;
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(
            events[0].content,
            format!(
                "developer commented on c1 \"Title c1\":\n{long}\n2 files: hylla_board_entry_get"
            )
        );
    }

    /// An item's links ride beside its text, so the event says it has them and where to read
    /// what each key points at; the text alone would leave `./ref/<key>` unexplained.
    #[tokio::test]
    async fn an_item_names_its_links() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "c1", "orchestrator", &[]).await;
        let other = card(&work, "c2", "orchestrator", &[]).await;
        work.entry_with_links(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "linked".to_owned(),
                author: author("developer"),
                body: "see [the other card](./ref/c)".to_owned(),
                to: names(&["orchestrator"]),
            },
            &on.id,
            Vec::new(),
            hylla_work::EntryMeta::default(),
            hylla_work::ItemLinks {
                links: vec![hylla_work::NewLink {
                    key: "c".to_owned(),
                    target: hylla_work::NewLinkTarget::Card(other.id.clone()),
                }],
                names: hylla_settings::BoardNames::default(),
            },
        )
        .await
        .expect("a comment with a link");

        let mut watcher = Watcher::start(channel(Some("c1")), Arc::clone(&work), None);
        let events = take(&mut watcher).await;
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(
            events[0].content,
            "developer commented on c1 \"Title c1\":\nsee [the other card](./ref/c)\n\
             1 link: hylla_board_entry_get"
        );
    }

    /// A handed-over item carries a `delivered` receipt from the channel's
    /// author, so the person sees it reached the session.
    #[tokio::test]
    async fn a_sent_item_is_recorded_as_delivered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "c1", "orchestrator", &[]).await;
        let said = comment(&work, &on, "c", "developer", &["orchestrator"]).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        assert!(
            work.receipts_of(std::slice::from_ref(&said.id))
                .await
                .expect("receipts")[&said.id]
                .is_empty(),
            "nothing is delivered before it is sent"
        );
        take(&mut watcher).await;
        let receipts = work
            .receipts_of(std::slice::from_ref(&said.id))
            .await
            .expect("receipts");
        let stages: Vec<(String, ReceiptStage)> = receipts[&said.id]
            .iter()
            .map(|r| (r.to.clone(), r.stage))
            .collect();
        assert_eq!(
            stages,
            vec![("orchestrator".to_owned(), ReceiptStage::Delivered)]
        );
    }

    #[tokio::test]
    async fn speaking_as_routes_delivery_and_receipts_to_the_new_author() {
        let dir = tempfile::tempdir().expect("directory");
        let work = work(&dir).await;
        let on = card(&work, "speaker-card", "developer", &[]).await;
        let said = comment(&work, &on, "speaker-note", "developer", &["reviewer"]).await;
        let mut watcher = Watcher::start(
            channel(None).speaking_as(author("reviewer")),
            Arc::clone(&work),
            None,
        );
        let events = take(&mut watcher).await;
        assert!(events.iter().any(|event| event.item == said.id));
        let receipts = work
            .receipts_of(std::slice::from_ref(&said.id))
            .await
            .expect("receipts");
        let stages: Vec<_> = receipts[&said.id]
            .iter()
            .map(|receipt| (receipt.to.clone(), receipt.stage))
            .collect();
        assert_eq!(
            stages,
            vec![("reviewer".to_owned(), ReceiptStage::Delivered)]
        );
    }

    /// The person's board changes reach the orchestrator as `board_change`
    /// events; an agent's change and an entry that says it
    /// notifies no one never do; a card leaving the person's own column
    /// arrives whole (item 3).
    #[tokio::test]
    async fn the_persons_board_changes_reach_the_orchestrator_and_nothing_else_does() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: names(&["orchestrator"]),
            })
            .await
            .expect("recipients");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let on = work
            .create_card(
                NewCard {
                    key: "c1".to_owned(),
                    author: author("orchestrator"),
                    title: "Title c1".to_owned(),
                    column: "drafts".to_owned(),
                    body: "the draft text".to_owned(),
                    // A draft leaves Drafts only for whom it names.
                    to: names(&["orchestrator"]),
                },
                &declared,
            )
            .await
            .expect("card");
        let board = hylla_work::Board::new(&work, &settings);
        let developer = author(hylla_work::DEVELOPER);
        board
            .place(&on, &developer, "ready", None)
            .await
            .expect("out of drafts");
        let on = work.node(&on.id).await.expect("read");
        board
            .pin(&on, &author("orchestrator"), true)
            .await
            .expect("an agent's change");
        work.create_entry(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "quiet".to_owned(),
                author: author("developer"),
                body: "just a note".to_owned(),
                to: names(&["orchestrator"]),
            },
            &[(WorkEdgeKind::On, on.id.clone())],
            hylla_work::EntryMeta {
                label: None,
                notify: Some(false),
            },
        )
        .await
        .expect("quiet entry");

        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        let events = take(&mut watcher).await;
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].meta["kind"], "board_change");
        assert_eq!(events[0].meta["action"], "moved");
        assert_eq!(
            events[0].content,
            "developer changed c1 \"Title c1\":\nMoved to Ready.\n\nTitle c1\nthe draft text"
        );
    }

    /// The person's own draft, saved for someone and then sent, reaches that
    /// someone once: the send arrives whole, so the card is not told again.
    #[tokio::test]
    async fn a_sent_draft_reaches_its_recipient_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let developer = author(hylla_work::DEVELOPER);
        let draft = work
            .create_card(
                NewCard {
                    key: "idea".to_owned(),
                    author: developer.clone(),
                    title: "An idea".to_owned(),
                    column: "drafts".to_owned(),
                    body: "the draft text".to_owned(),
                    to: names(&["orchestrator"]),
                },
                &declared,
            )
            .await
            .expect("draft");
        hylla_work::Board::new(&work, &settings)
            .place(&draft, &developer, "ready", None)
            .await
            .expect("sent");
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        let events = take(&mut watcher).await;
        let kinds: Vec<&str> = events.iter().map(|e| e.meta["kind"].as_str()).collect();
        assert_eq!(events.len(), 1, "told more than once: {kinds:?} {events:?}");
    }

    /// The person's unsent comment, naming the orchestrator, is the person's
    /// alone: its channel hears nothing of it, while a comment
    /// sent beside it is heard.
    #[tokio::test]
    async fn an_unsent_comment_draft_reaches_no_channel() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let on = work
            .create_card(
                NewCard {
                    key: "plan".to_owned(),
                    author: author("planner"),
                    title: "Plan".to_owned(),
                    column: "ready".to_owned(),
                    body: "the plan".to_owned(),
                    to: Vec::new(),
                },
                &declared,
            )
            .await
            .expect("card");
        let limits = hylla_work::WorkLimits::resolve(&{
            let mut cascade = hylla_config::Cascade::new();
            cascade.push(
                hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                    .expect("limits definition"),
            );
            cascade
        })
        .expect("limits");
        work.draft_save(
            &hylla_work::DraftTarget::Comment {
                card: on.id.clone(),
            },
            hylla_work::DraftText {
                text: "not yet, orchestrator".to_owned(),
                to: names(&["orchestrator"]),
                links: Vec::new(),
            },
            None,
            &limits,
        )
        .await
        .expect("draft");
        work.create_entry(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "sent".to_owned(),
                author: author(hylla_work::DEVELOPER),
                body: "this one is sent".to_owned(),
                to: names(&["orchestrator"]),
            },
            &[(WorkEdgeKind::On, on.id.clone())],
            hylla_work::EntryMeta::default(),
        )
        .await
        .expect("sent comment");
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        let events = take(&mut watcher).await;
        assert_eq!(events.len(), 1, "{events:?}");
        assert!(events[0].content.contains("this one is sent"), "{events:?}");
        assert!(
            events.iter().all(|e| !e.content.contains("not yet")),
            "{events:?}"
        );
    }

    /// A recipient added to a card later is told exactly once, by the card
    /// itself, naming who added them, and is not sent the change line too.
    /// Removed, they hear nothing more: not the line, not the card again. One
    /// added and removed before the next look is told nothing.
    #[tokio::test]
    async fn an_added_recipient_is_told_once_and_a_removed_one_hears_nothing_more() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: names(&["planner"]),
            })
            .await
            .expect("recipients");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let make = |key: &str| NewCard {
            key: key.to_owned(),
            author: author("developer"),
            title: format!("Title {key}"),
            column: "ready".to_owned(),
            body: format!("body of {key}"),
            to: names(&["planner"]),
        };
        let on = work.create_card(make("c1"), &declared).await.expect("card");
        let brief = work.create_card(make("c2"), &declared).await.expect("card");
        comment(&work, &on, "early", "planner", &["developer"]).await;
        let board = hylla_work::Board::new(&work, &settings);
        let developer = author(hylla_work::DEVELOPER);

        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
        assert!(take(&mut watcher).await.is_empty(), "not a recipient yet");

        let on = board
            .set_recipients(&on, &developer, names(&["planner", "orchestrator"]))
            .await
            .expect("added");
        let brief = board
            .set_recipients(&brief, &developer, names(&["planner", "orchestrator"]))
            .await
            .expect("added");
        board
            .set_recipients(&brief, &developer, names(&["planner"]))
            .await
            .expect("removed before it was told");
        let events = take(&mut watcher).await;
        assert_eq!(events.len(), 1, "one notice, the card itself: {events:?}");
        assert_eq!(events[0].meta["kind"], "card");
        assert_eq!(events[0].meta["item_id"], on.id.to_string());
        assert_eq!(
            events[0].content,
            "developer added you to card c1: Title c1\nbody of c1"
        );
        assert!(take(&mut watcher).await.is_empty(), "told once");

        let mut fresh = Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
        let again = take(&mut fresh).await;
        assert_eq!(
            again
                .iter()
                .map(|e| e.meta["item_id"].clone())
                .collect::<Vec<_>>(),
            [on.id.to_string()],
            "a new session is offered only the card, until it is received"
        );
        work.record_receipt(&on.id, &author("orchestrator"), ReceiptStage::Received)
            .await
            .expect("received");

        board
            .set_recipients(&on, &developer, names(&["planner"]))
            .await
            .expect("removed");
        comment(&work, &on, "later", "developer", &["planner"]).await;
        assert!(
            take(&mut watcher).await.is_empty(),
            "a removed recipient hears nothing more"
        );
        let mut fresh = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        assert!(take(&mut fresh).await.is_empty(), "nor in a new session");
    }

    /// What is overdue for a session is what a channel would still send it, aged
    /// from when it was added to a card, stopped only by Received, and bounded by
    /// the reader's sight.
    #[tokio::test]
    async fn unreceived_items_age_from_the_add_and_stop_at_received_and_sight() {
        use hylla_work::{Observed, Reader, Sight};
        let known =
            |head: &WorkHead, who: &str, as_names: &[&str], sight: &Sight| match unreceived_items(
                head,
                &author(who),
                &names(as_names),
                sight,
                None,
            )
            .expect("read")
            {
                Observed::Known(items) => items,
                Observed::Unknown => panic!("every item here says when it was sent"),
            };
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let on = work
            .create_card(
                NewCard {
                    key: "c1".to_owned(),
                    author: author("developer"),
                    title: "Title c1".to_owned(),
                    column: "ready".to_owned(),
                    body: "body of c1".to_owned(),
                    to: names(&["planner"]),
                },
                &declared,
            )
            .await
            .expect("card");
        let board = hylla_work::Board::new(&work, &settings);
        let on = board
            .set_recipients(
                &on,
                &author(hylla_work::DEVELOPER),
                names(&["planner", "b-late"]),
            )
            .await
            .expect("added");

        let sees_all = Sight::new(Reader::Agent, BTreeSet::new());
        let head = work.head().await.expect("head");
        let added = head
            .sources_into(&on.id, WorkEdgeKind::On)
            .into_iter()
            .map(|id| head.node(&id).expect("line"))
            .find(|line| matches!(line.change, Some(BoardChange::Recipients { .. })))
            .expect("the line that added it");
        let items = known(&head, "b-late", &["b-late"], &sees_all);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].item, on.id);
        assert_eq!(
            Some(items[0].sent_at),
            added
                .sent_at
                .as_deref()
                .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok()),
            "its age starts at the add"
        );

        let hidden = Sight::new(Reader::Agent, BTreeSet::from(["ready".to_owned()]));
        assert!(
            known(&head, "b-late", &["b-late"], &hidden).is_empty(),
            "a private card gives nothing"
        );

        work.record_receipt(&on.id, &author("b-late"), ReceiptStage::Delivered)
            .await
            .expect("delivered");
        let head = work.head().await.expect("head");
        assert_eq!(
            known(&head, "b-late", &["b-late"], &sees_all).len(),
            1,
            "delivered is not received"
        );
        work.record_receipt(&on.id, &author("b-late"), ReceiptStage::Received)
            .await
            .expect("received");
        let head = work.head().await.expect("head");
        assert!(known(&head, "b-late", &["b-late"], &sees_all).is_empty());

        let by_alias = comment(&work, &on, "to-old", "planner", &["b-older"]).await;
        comment(&work, &on, "own", "b-late", &["planner"]).await;
        let head = work.head().await.expect("head");
        assert!(known(&head, "b-late", &["b-late"], &sees_all).is_empty());
        let items = known(&head, "b-late", &["b-late", "b-older"], &sees_all);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].item, by_alias.id, "not its own comment");
        assert!(
            known(&head, "b-late", &["b-late", "b-older"], &hidden).is_empty(),
            "a comment on a private card gives nothing, as the card does"
        );
    }

    /// What delivery skips is never sent, so it never counts as unreceived: an item on an
    /// archived card leaves the answer under the shipped row and stays with no row. A
    /// declared `waiting` skip makes the answer Unknown, never a shorter list. Items come
    /// oldest first, as a channel sends them, whatever their kind.
    #[tokio::test]
    async fn unreceived_items_leave_out_what_delivery_skips_and_come_oldest_first() {
        use hylla_settings::{BoardDeliverySettings, BoardDeliveryState};
        use hylla_work::{Observed, Reader, Sight};
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let new = |key: &str, to: &[&str]| NewCard {
            key: key.to_owned(),
            author: author("orch"),
            title: key.to_owned(),
            column: "ready".to_owned(),
            body: "body".to_owned(),
            to: names(to),
        };
        let keep = work
            .create_card(new("keep", &[]), &declared)
            .await
            .expect("card");
        let shelf = work
            .create_card(new("shelf", &[]), &declared)
            .await
            .expect("card");
        let on_shelf = comment(&work, &shelf, "on-shelf", "orch", &["b-x"]).await;
        let older = comment(&work, &keep, "older", "orch", &["b-x"]).await;
        let newer_card = work
            .create_card(new("newer", &["b-x"]), &declared)
            .await
            .expect("card");
        work.archive_card(&shelf, author("orch"))
            .await
            .expect("archived");

        let head = work.head().await.expect("head");
        let sight = Sight::new(Reader::Agent, BTreeSet::new());
        let read = |delivery: Option<&BoardDeliverySettings>| {
            unreceived_items(&head, &author("b-x"), &names(&["b-x"]), &sight, delivery)
                .expect("read")
        };
        let ids = |observed: Observed<Vec<hylla_work::UnreceivedItem>>| match observed {
            Observed::Known(items) => items.into_iter().map(|i| i.item).collect::<Vec<_>>(),
            Observed::Unknown => panic!("every item here says when it was sent"),
        };

        let shipped = hylla_settings::shipped_board_delivery().expect("seed");
        assert_eq!(
            ids(read(Some(&shipped))),
            vec![older.id.clone(), newer_card.id.clone()],
            "the archived card's item is left out; the comment, older, comes before the card"
        );
        assert_eq!(
            ids(read(None)),
            vec![on_shelf.id.clone(), older.id.clone(), newer_card.id.clone()],
            "control: with no row the archived card's item counts"
        );
        let waiting = BoardDeliverySettings {
            skip_states: vec![BoardDeliveryState::Waiting],
            skip_columns: Vec::new(),
        };
        assert!(
            matches!(read(Some(&waiting)), Observed::Unknown),
            "a waiting skip cannot be read here, so it says so"
        );
        let nothing = BoardDeliverySettings {
            skip_states: Vec::new(),
            skip_columns: Vec::new(),
        };
        assert_eq!(
            ids(read(Some(&nothing))).len(),
            3,
            "control: an empty row skips nothing"
        );
    }

    /// Nothing on a card in a column that is the person's alone reaches the
    /// orchestrator, whoever it names: not the card, not a
    /// comment on it, not an edit while it is there. The one line saying the
    /// card went in does, naming the card by its key alone, so a title
    /// changed inside never shows.
    #[tokio::test]
    async fn nothing_in_a_private_column_reaches_the_orchestrator_but_the_line_in() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: names(&["orchestrator"]),
            })
            .await
            .expect("recipients");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let new = |key: &str, column: &str| NewCard {
            key: key.to_owned(),
            author: author(hylla_work::DEVELOPER),
            title: format!("SECRET {key}"),
            column: column.to_owned(),
            body: format!("secret body {key}"),
            to: names(&["orchestrator"]),
        };
        let draft = work
            .create_card(new("d1", "drafts"), &declared)
            .await
            .expect("draft");
        comment(&work, &draft, "inside", "developer", &["orchestrator"]).await;
        let open = work
            .create_card(new("o1", "ready"), &declared)
            .await
            .expect("open");
        let board = hylla_work::Board::new(&work, &settings);
        let developer = author(hylla_work::DEVELOPER);
        board
            .place(&open, &developer, "drafts", None)
            .await
            .expect("into drafts");
        let open = work.node(&open.id).await.expect("read");
        board
            .edit(
                &open,
                &developer,
                Some("SECRET renamed".to_owned()),
                None,
                &WorkLimits::resolve(&cascade()).expect("limits"),
            )
            .await
            .expect("edit inside");

        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        let events = take(&mut watcher).await;
        assert!(
            events.iter().all(|e| !e.content.contains("SECRET renamed")
                && !e.content.contains("secret body d1")
                && !e.content.contains("says inside")),
            "a draft leaked: {events:?}"
        );
        let kinds: Vec<(&str, &str)> = events
            .iter()
            .map(|e| (e.meta["card_id"].as_str(), e.meta["kind"].as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![("o1", "board_change")],
            "only the line saying the card went in; the card itself is private now: {events:?}"
        );
        assert_eq!(
            events[0].content,
            "developer changed o1 \"o1\":\nMoved from Ready to Drafts."
        );
    }

    /// A re-parent line reaching the orchestrator names each parent as it is
    /// when sent: a public one by its title then, one in the person's own
    /// columns only as a private card, though it was public when the line
    /// was written.
    #[tokio::test]
    async fn a_re_parent_line_names_a_private_parent_only_as_private() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: names(&["orchestrator"]),
            })
            .await
            .expect("recipients");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let new = |key: &str| NewCard {
            key: key.to_owned(),
            author: author("orchestrator"),
            title: format!("SECRET {key}"),
            column: "ready".to_owned(),
            body: "b".to_owned(),
            to: Vec::new(),
        };
        let open = work.create_card(new("open"), &declared).await.expect("o");
        let hush = work.create_card(new("hush"), &declared).await.expect("h");
        let kid = work.create_card(new("kid"), &declared).await.expect("k");
        let other = work.create_card(new("oth"), &declared).await.expect("x");
        let board = hylla_work::Board::new(&work, &settings);
        let developer = author(hylla_work::DEVELOPER);
        board
            .reparent(&kid, &developer, Some(&hush.id))
            .await
            .expect("under hush");
        board
            .reparent(&other, &developer, Some(&open.id))
            .await
            .expect("under open");
        board
            .place(&hush, &developer, "drafts", None)
            .await
            .expect("hush goes private");

        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        let events = take(&mut watcher).await;
        let said = |card: &str| {
            events
                .iter()
                .find(|e| e.meta["card_id"] == card && e.meta["action"] == "reparented")
                .unwrap_or_else(|| panic!("{card}: {events:?}"))
                .content
                .clone()
        };
        assert_eq!(
            said("kid"),
            "developer changed kid \"SECRET kid\":\nPut under a private card."
        );
        assert!(!said("kid").contains(hush.id.as_str()));
        assert_eq!(
            said("oth"),
            "developer changed oth \"SECRET oth\":\nPut under “SECRET open”."
        );
    }

    /// A settings request on `on`, not decided yet, and the changes it asks.
    async fn asked_settings(
        work: &WorkGraph,
        settings: &hylla_settings::SettingsDb,
        on: &WorkNode,
    ) -> (WorkNode, hylla_settings::SettingsChangeSet) {
        let copy = settings.scratch_copy().await.expect("copy");
        copy.db()
            .setting_set("probe.on", &serde_json::json!(true))
            .await
            .expect("write the copy");
        let changes = copy.changes().await.expect("compare");
        let question = work
            .ask_settings(
                &on.id,
                NewQuestion {
                    key: format!("ask-{}", on.id.as_str().replace(['/', '@', '.'], "-")),
                    author: author("asker"),
                    title: "Approve a settings change?".to_owned(),
                    body: "One setting.".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                hylla_work::AskedChange {
                    reason: None,
                    calls: Vec::new(),
                    changes: changes.clone(),
                },
                &WorkLimits::resolve(&cascade()).expect("limits"),
            )
            .await
            .expect("ask");
        (question, changes)
    }

    /// A settings request on `on` that `settings.db` decided and the board has not
    /// answered: what a reader of the board must already go by.
    async fn decided_ahead(
        work: &WorkGraph,
        settings: &hylla_settings::SettingsDb,
        on: &WorkNode,
    ) -> WorkNode {
        let (question, changes) = asked_settings(work, settings, on).await;
        settings
            .settings_request_decide(
                question.id.as_str(),
                hylla_settings::SettingsDecision::Approve,
                &changes,
            )
            .await
            .expect("record only");
        question
    }

    /// A recorded move into a private column stops what the channel sends, though the
    /// card's row still says an open column: no key, no title, no words, and no receipt
    /// saying it went. The card beside it is delivered.
    #[tokio::test]
    async fn a_decision_into_a_private_column_stops_what_the_channel_sends() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let hush = card(&work, "hush", "developer", &[]).await;
        let open = card(&work, "open", "developer", &[]).await;
        let said = comment(&work, &hush, "hush-words", "writer", &["orchestrator"]).await;
        let kept = comment(&work, &open, "open-words", "writer", &["orchestrator"]).await;
        decided_ahead(&work, &settings, &hush).await;
        settings
            .board_column_set_private("done", true)
            .await
            .expect("private");

        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        let events = take(&mut watcher).await;
        let items: Vec<&NodeId> = events.iter().map(|e| &e.item).collect();
        assert_eq!(items, vec![&kept.id], "{events:?}");
        assert!(
            events
                .iter()
                .all(|e| !e.content.contains("hush") && e.meta["card_id"] != "hush"),
            "{events:?}"
        );
        let head = work.head().await.expect("head");
        assert!(
            head.receipts_of(&said.id).expect("receipts").is_empty(),
            "nothing went, so nothing says it did"
        );
        assert!(
            !head.receipts_of(&kept.id).expect("receipts").is_empty(),
            "the control: what went says so"
        );
    }

    /// A card a recorded decision puts in a column is judged by the columns read
    /// after that decision: the column turned private once the scan has read the
    /// decisions hides what waits on the card, then and on the next tick. The same
    /// scan with no change sends it.
    #[tokio::test]
    async fn a_decided_column_made_private_after_the_decisions_were_read_hides_its_card() {
        for hide in [false, true] {
            let dir = tempfile::tempdir().expect("tempdir");
            let work = work(&dir).await;
            let settings = polling_settings(&dir).await;
            let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
            let rival = hylla_settings::SettingsDb::open(&path)
                .await
                .expect("external settings");
            let hush = card(&work, "hush", "developer", &[]).await;
            let said = comment(&work, &hush, "hush-words", "writer", &["orchestrator"]).await;
            decided_ahead(&work, &settings, &hush).await;
            let mut watcher =
                Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
            let ran = std::cell::Cell::new(false);
            let (ran_at, rival_at) = (&ran, &rival);
            let events = watcher
                .poll_between(
                    || std::future::ready(()),
                    |stage| async move {
                        if stage != recipient_read::ScanStage::PlacesRead {
                            return;
                        }
                        ran_at.set(true);
                        if hide {
                            rival_at
                                .board_column_set_private("done", true)
                                .await
                                .expect("private");
                        }
                    },
                )
                .await
                .expect("interleaved poll");
            assert!(ran.get(), "hide {hide}: the scan read its decisions");
            let names_it = |events: &[ChannelEvent]| {
                events.iter().any(|e| {
                    e.item == said.id || e.meta["card_id"] == "hush" || e.content.contains("hush")
                })
            };
            if hide {
                assert!(!names_it(&events), "a private card was sent: {events:?}");
                let next = take(&mut watcher).await;
                assert!(!names_it(&next), "a private card was sent: {next:?}");
            } else {
                let items: Vec<&NodeId> = events.iter().map(|e| &e.item).collect();
                assert_eq!(items, vec![&said.id], "the control: {events:?}");
            }
        }
    }

    /// A decision is written to `settings.db` alone, so the board's mark does not move.
    /// The next poll still reconsiders what it held back for sending.
    #[tokio::test]
    async fn a_decision_alone_takes_an_item_back_from_the_next_send() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let on = card(&work, "hush", "developer", &[]).await;
        let said = comment(&work, &on, "hush-words", "writer", &["orchestrator"]).await;
        let (question, changes) = asked_settings(&work, &settings, &on).await;
        settings
            .board_column_set_private("done", true)
            .await
            .expect("private");
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
        let mut pending = watcher.poll().await.expect("no decision yet");
        assert!(pending.iter().any(|e| e.item == said.id), "{pending:?}");

        let written = work.high_water().await.expect("before");
        settings
            .settings_request_decide(
                question.id.as_str(),
                hylla_settings::SettingsDecision::Approve,
                &changes,
            )
            .await
            .expect("record only");
        assert_eq!(work.high_water().await.expect("after"), written);

        let before = (watcher.last, watcher.eligibility_completed);
        let fresh = watcher.poll().await.expect("the decision is seen");
        assert!(fresh.iter().all(|e| e.item != said.id), "{fresh:?}");
        watcher.replace_pending(&mut pending, before, fresh);
        assert!(
            pending.iter().all(|e| e.item != said.id),
            "no held item goes out: {pending:?}"
        );
    }

    /// The reverse: a recorded move out of a private column delivers what waits on that
    /// card, though its row still says the private column. Only that card comes back.
    #[tokio::test]
    async fn a_decision_out_of_a_private_column_delivers_what_waits() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let moved = card(&work, "moved", "developer", &[]).await;
        let kept = card(&work, "kept", "developer", &[]).await;
        let back = comment(&work, &moved, "moved-words", "writer", &["orchestrator"]).await;
        comment(&work, &kept, "kept-words", "writer", &["orchestrator"]).await;
        decided_ahead(&work, &settings, &moved).await;
        settings
            .board_column_set_private("todo", true)
            .await
            .expect("private");

        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        let events = take(&mut watcher).await;
        let items: Vec<&NodeId> = events.iter().map(|e| &e.item).collect();
        assert_eq!(items, vec![&back.id], "{events:?}");
        assert!(events[0].content.contains("Title moved"), "{events:?}");
    }

    /// What one tick of [`Watcher::run`] hands over, its send left out: the
    /// columns sample, the poll with `after_sample` at its sample boundary, the
    /// send queue kept or replaced as `run` does, and items taken until a
    /// replay. The time cap on one tick's sends is left out, so a tick is
    /// deterministic.
    async fn tick_hands<F, Fut>(
        watcher: &mut Watcher,
        pending: &mut Vec<ChannelEvent>,
        after_sample: F,
    ) -> Vec<ChannelEvent>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        watcher.columns_changed().await.expect("columns");
        let before = (watcher.last, watcher.eligibility_completed);
        let fresh = watcher.poll_after_sample(after_sample).await.expect("poll");
        watcher.replace_pending(pending, before, fresh);
        take_until_replay(pending)
    }

    /// The items one tick takes from its send queue: up to and with the first
    /// replay, as [`Watcher::run`] yields at a replay.
    fn take_until_replay(pending: &mut Vec<ChannelEvent>) -> Vec<ChannelEvent> {
        let mut handed = Vec::new();
        while !pending.is_empty() {
            let event = pending.remove(0);
            let replay = event.replay;
            handed.push(event);
            if replay {
                break;
            }
        }
        handed
    }

    /// What a serve with no memory of earlier polls owes `watcher`'s name now,
    /// oldest first: the board read whole at its newest write, under the
    /// settings as they are now. It takes no shortcut of
    /// [`Watcher::poll_after_sample`]: no data-version or high-water early
    /// return, no settings sameness check, no kept view, no kept send queue.
    /// It reads no field of `watcher` but its name, its pin, its stores and
    /// `sent`. `sent` is what this session handed over; a serve keeps it in
    /// memory, so a restarted serve lacks it and replays from the receipts.
    async fn owed_from_scratch(watcher: &Watcher) -> Vec<ChannelEvent> {
        let written = watcher.work.high_water().await.expect("high water");
        let author = watcher.channel.author.as_str();
        let (private, names) = match &watcher.settings {
            Some(db) => (
                hylla_work::board_columns(db)
                    .await
                    .expect("columns")
                    .private(),
                db.board_names().await.expect("names").all_names_of(author),
            ),
            None => (BTreeSet::new(), vec![author.to_owned()]),
        };
        let (mut head, _, _) = watcher
            .work
            .recipient_head_cached_at(&names, written, None)
            .await
            .expect("head");
        let decided = match &watcher.settings {
            Some(db) => {
                let scan = (&watcher.channel, names.as_slice(), &watcher.sent);
                decisions_a_scan_needs(&watcher.work, &head, scan, db)
                    .await
                    .expect("decisions")
            }
            None => DecisionsAhead::default(),
        };
        let policy = match &watcher.settings {
            Some(db) => Some(db.require_board_delivery().await.expect("delivery")),
            None => None,
        };
        let events = due_events(
            &mut head,
            &watcher.channel,
            &names,
            &watcher.sent,
            &private,
            &decided,
        )
        .await
        .expect("due");
        declared_due_events(
            &watcher.work,
            &head,
            events,
            &decided,
            policy.as_ref(),
            &mut Default::default(),
        )
        .await
        .expect("declared")
    }

    /// Two serves of one name on one board, driven by one script: `served`
    /// polls as a serve does; `reference` keeps only what it handed over and
    /// at every tick takes its send queue from [`owed_from_scratch`]. Both
    /// must hand over the same events, in the same order, with the same
    /// replay marks, and keep the same send queue, at every tick.
    struct Differential {
        served: Watcher,
        reference: Watcher,
        served_pending: Vec<ChannelEvent>,
        reference_pending: Vec<ChannelEvent>,
        /// Every event handed over, by step, for the script's own checks.
        log: Vec<(String, Vec<ChannelEvent>)>,
        /// Every read the served serve made, oldest first.
        paths: Vec<CursorAdvance>,
    }

    impl Differential {
        fn start(work: &Arc<WorkGraph>, settings: &hylla_settings::SettingsDb) -> Self {
            let served = Watcher::start(channel(None), Arc::clone(work), Some(settings.clone()));
            let reference = Watcher::start(channel(None), Arc::clone(work), Some(settings.clone()));
            Self {
                served,
                reference,
                served_pending: Vec::new(),
                reference_pending: Vec::new(),
                log: Vec::new(),
                paths: Vec::new(),
            }
        }

        /// A serve restart: both serves start again, the reference still the
        /// reference. The log and the reads are kept.
        fn restart(&mut self, work: &Arc<WorkGraph>, settings: &hylla_settings::SettingsDb) {
            let log = std::mem::take(&mut self.log);
            let paths = std::mem::take(&mut self.paths);
            *self = Self::start(work, settings);
            self.log = log;
            self.paths = paths;
        }

        /// One tick of both serves; `after_sample` runs inside the served
        /// one's poll, between its sample and its read. Both polls run before
        /// either records its deliveries, so each reads the same board.
        async fn tick_with<F, Fut>(&mut self, step: &str, after_sample: F) -> Vec<ChannelEvent>
        where
            F: FnOnce() -> Fut,
            Fut: std::future::Future<Output = ()>,
        {
            let served = tick_hands(&mut self.served, &mut self.served_pending, after_sample).await;
            self.paths.append(&mut self.served.read.advances);
            // A kept view at another write than the one read last costs every
            // later read its decodes and hands over the same events.
            assert_eq!(
                self.served.read.view().map(WorkHead::at),
                self.served.last,
                "step {step}: the served serve keeps the view it read last"
            );
            self.reference_pending = owed_from_scratch(&self.reference).await;
            let reference = take_until_replay(&mut self.reference_pending);
            assert_eq!(
                served, reference,
                "step {step}: the two serves handed over different events"
            );
            assert_eq!(
                self.served_pending, self.reference_pending,
                "step {step}: the two serves keep different send queues"
            );
            self.served
                .delivered_batch(&served)
                .await
                .expect("served delivered");
            self.reference
                .delivered_batch(&reference)
                .await
                .expect("reference delivered");
            served
        }

        /// Ticks until neither serve hands anything over, at most `TICKS`
        /// times. Returns what was handed over.
        // Keep the 34 calls in differential_script from reserving a full tick
        // future apiece in its unoptimized poll frame.
        fn settle<'a>(&'a mut self, step: &'a str) -> impl Future<Output = Vec<ChannelEvent>> + 'a {
            Box::pin(self.settle_ticks(step))
        }

        async fn settle_ticks(&mut self, step: &str) -> Vec<ChannelEvent> {
            const TICKS: usize = 30;
            let mut all = Vec::new();
            for _ in 0..TICKS {
                let handed = self.tick_with(step, || std::future::ready(())).await;
                if handed.is_empty() && self.served_pending.is_empty() {
                    self.log.push((step.to_owned(), all.clone()));
                    return all;
                }
                all.extend(handed);
            }
            panic!("step {step}: still handing over after {TICKS} ticks");
        }
    }

    /// The differential harness: a serve as it runs today and a reference
    /// that works out from scratch at every tick what is owed go through one
    /// script and hand over the same events after every step. The reference
    /// shares none of the served poll's shortcuts and stays on a full read
    /// when the served path changes. Each settings write that changes what is
    /// due is followed by a tick before any board write, so a missed re-read
    /// shows there and is not healed by the next write.
    #[tokio::test]
    async fn a_served_poll_hands_over_what_a_full_read_does_after_every_step() {
        for format in BOARD_FORMATS {
            differential_script(format).await;
        }
    }

    async fn differential_script(format: BoardFormat) {
        let dir = tempfile::tempdir().expect("tempdir");
        prepare_board_file(&dir.path().join("work.db"), format).expect("board file");
        let work = work(&dir).await;
        let rival = self::work(&dir).await;
        let settings = polling_settings(&dir).await;
        let board = hylla_work::Board::new(&work, &settings);
        let developer = author(hylla_work::DEVELOPER);
        let me = "orchestrator";
        let ids = |events: &[ChannelEvent]| -> Vec<NodeId> {
            events.iter().map(|e| e.item.clone()).collect()
        };
        let mut both = Differential::start(&work, &settings);
        assert!(both.settle("an empty board").await.is_empty());

        // Cards and comments to the reader.
        let c1 = card(&work, "c1", "developer", &[me]).await;
        let said = comment(&work, &c1, "c1-words", "planner", &[me]).await;
        let first = ids(&both.settle("cards and comments").await);
        assert!(
            first.contains(&c1.id) && first.contains(&said.id),
            "{first:?}"
        );

        let mut recipients = async || {
            // Receipts by the reader and by another recipient.
            let c2 = card(&work, "c2", "developer", &[me, "planner"]).await;
            assert!(ids(&both.settle("a card to two").await).contains(&c2.id));
            work.record_receipt(&c2.id, &author("planner"), ReceiptStage::Received)
                .await
                .expect("planner received");
            let mark = both.paths.len();
            both.settle("another recipient's receipt").await;
            let skipped = both.paths[mark..].iter().all(CursorAdvance::is_skip);
            assert!(skipped, "{format:?}: {:?}", &both.paths[mark..]);
            work.record_receipt(&c2.id, &author(me), ReceiptStage::Received)
                .await
                .expect("received");
            both.settle("the reader's own receipt").await;

            // A recipient added and removed.
            let c3 = card(&work, "c3", "developer", &["planner"]).await;
            both.settle("a card to someone else").await;
            let c3 = board
                .set_recipients(&c3, &developer, names(&["planner", me]))
                .await
                .expect("added");
            assert!(ids(&both.settle("added").await).contains(&c3.id));
            board
                .set_recipients(&c3, &developer, names(&["planner"]))
                .await
                .expect("removed");
            comment(&work, &c3, "c3-after", "developer", &["planner"]).await;
            both.settle("removed").await;

            // A name changed: an old name becomes an alias of the reader. The item
            // to the old name is written first, so the alias alone, a settings
            // write with no board write after it, is what makes it due.
            let by_old = comment(&work, &c1, "to-old", "planner", &["old-orch"]).await;
            assert!(
                !ids(&both.settle("to a name not yet the reader's").await).contains(&by_old.id)
            );
            settings
                .board_aliases_set(
                    &dir.path().join("board-sessions"),
                    &hylla_settings::BoardAliases {
                        aliases: [("old-orch".to_owned(), me.to_owned())].into(),
                    },
                )
                .await
                .expect("alias");
            assert!(ids(&both.settle("an alias").await).contains(&by_old.id));
            c2
        };
        let c2 = recipients().await;

        // A card into a private column and out of it.
        // It names the reader: a card that names no one cannot leave a private column.
        let c4 = card(&work, "c4", "developer", &[me]).await;
        both.settle("a card for the private column").await;
        settings
            .board_column_set_private("done", true)
            .await
            .expect("private");
        both.settle("a column made private").await;
        board
            .place(&c4, &developer, "done", None)
            .await
            .expect("into done");
        let hidden = comment(&work, &c4, "c4-hidden", "planner", &[me]).await;
        let inside = both.settle("into a private column").await;
        assert!(!ids(&inside).contains(&hidden.id), "{inside:?}");
        let c4 = work.node(&c4.id).await.expect("read");
        board
            .place(&c4, &developer, "todo", None)
            .await
            .expect("out of done");
        assert!(
            ids(&both.settle("out of a private column").await).contains(&hidden.id),
            "what waited arrives"
        );

        // Archive and restore.
        let c5 = card(&work, "c5", "developer", &[]).await;
        both.settle("a card to archive").await;
        let c5 = work
            .archive_card(&c5, developer.clone())
            .await
            .expect("archive");
        let shelved = comment(&work, &c5, "c5-shelved", "planner", &[me]).await;
        both.settle("archived").await;
        let c5 = work
            .unarchive_card(&c5, developer.clone())
            .await
            .expect("restore");
        both.settle("restored").await;

        let mut waiting = async || {
            // A question and its answer with Waiting declared.
            let mut delivery = hylla_settings::shipped_board_delivery().expect("shipped");
            if !delivery
                .skip_states
                .contains(&hylla_settings::BoardDeliveryState::Waiting)
            {
                delivery
                    .skip_states
                    .push(hylla_settings::BoardDeliveryState::Waiting);
            }
            settings
                .board_delivery_set(&delivery)
                .await
                .expect("waiting declared");
            both.settle("waiting declared").await;
            let c6 = card(&work, "c6", "developer", &[]).await;
            let question = ask(&work, &c6, "c6-q", "planner", "Ready?").await;
            let held = comment(&work, &c6, "c6-held", "planner", &[me]).await;
            let waiting = both.settle("a waiting card").await;
            assert!(!ids(&waiting).contains(&held.id), "{waiting:?}");
            work.answer(&question, developer.clone(), "Yes.")
                .await
                .expect("answer");
            assert!(
                ids(&both.settle("the answer").await).contains(&held.id),
                "the answer releases what waited"
            );

            // Waiting no longer declared: the settings write alone releases what waited.
            let c9 = card(&work, "c9", "developer", &[]).await;
            ask(&work, &c9, "c9-q", "planner", "Ready too?").await;
            let held_too = comment(&work, &c9, "c9-held", "planner", &[me]).await;
            let waiting = both.settle("a second waiting card").await;
            assert!(!ids(&waiting).contains(&held_too.id), "{waiting:?}");
            let mut undeclared = delivery.clone();
            undeclared
                .skip_states
                .retain(|state| *state != hylla_settings::BoardDeliveryState::Waiting);
            settings
                .board_delivery_set(&undeclared)
                .await
                .expect("waiting undeclared");
            assert!(
                ids(&both.settle("waiting undeclared").await).contains(&held_too.id),
                "the settings write releases what waited"
            );
            settings
                .board_delivery_set(&delivery)
                .await
                .expect("waiting declared again");
            both.settle("waiting declared again").await;
        };
        waiting().await;

        let mut private_columns = async || {
            // A private column opened: the settings write alone releases what it held.
            let c8 = card(&work, "c8", "developer", &[me]).await;
            both.settle("a card for the held column").await;
            board
                .place(&c8, &developer, "done", None)
                .await
                .expect("into done");
            let held_in = comment(&work, &c8, "c8-kept", "planner", &[me]).await;
            let inside = both.settle("held in a private column").await;
            assert!(!ids(&inside).contains(&held_in.id), "{inside:?}");

            // A revealed move: a decision moves a card out of a column made private.
            // The decision's column, `done`, is opened first, or it would hide the card.
            settings
                .board_column_set_private("done", false)
                .await
                .expect("done opened");
            assert!(
                ids(&both.settle("done opened").await).contains(&held_in.id),
                "opening the column releases what it held"
            );
            let c7 = card(&work, "c7", "developer", &[]).await;
            let revealed = comment(&work, &c7, "c7-words", "planner", &[me]).await;
            let (request, changes) = asked_settings(&work, &settings, &c7).await;
            settings
                .board_column_set_private("todo", true)
                .await
                .expect("private");
            let withheld = both.settle("a request on a card in a private column").await;
            assert!(!ids(&withheld).contains(&revealed.id), "{withheld:?}");
            // The decision is a settings write alone; it is what reveals the card.
            settings
                .settings_request_decide(
                    request.id.as_str(),
                    hylla_settings::SettingsDecision::Approve,
                    &changes,
                )
                .await
                .expect("record only");
            assert!(
                ids(&both.settle("a revealed move").await).contains(&revealed.id),
                "the decision reveals the item"
            );
            settings
                .board_column_set_private("todo", false)
                .await
                .expect("open again");
            both.settle("open again").await;
        };
        private_columns().await;

        // A purge.
        work.archive_card(&c5, developer.clone())
            .await
            .expect("archive again");
        both.settle("archived again").await;
        let plan = work
            .plan_archive_purge(
                // A policy must keep someone's cards: no one who wrote on this board.
                &hylla_work::ArchivePurgePolicy::new(vec!["keeper".into()], Vec::new())
                    .expect("policy")
                    .with_declaration(hylla_settings::shipped_archive_purge().expect("declared")),
            )
            .await
            .expect("plan");
        work.execute_archive_purge(&plan).await.expect("purge");
        // The purge hands over nothing of its own: the item written while the
        // card was archived went once, before the purge, at the latest on restore.
        let purged = both.settle("a purge").await;
        assert!(!ids(&purged).contains(&shelved.id), "{purged:?}");
        assert!(
            both.log
                .iter()
                .any(|(_, events)| ids(events).contains(&shelved.id)),
            "the item written on the archived card went by its restore"
        );

        // A commit between the sample and the read of a tick that reads. A
        // write to no one comes first: a tick that stops at its sample keeps
        // the commit for the next one, as `cursor_poll` holds on its own.
        card(&work, "before-between", "developer", &["planner"]).await;
        let sampled = work.data_version().await.expect("sample");
        assert_ne!(sampled, both.served.work_completed, "{format:?}: it reads");
        let between = std::cell::OnceCell::new();
        let step = "a commit between sample and read";
        let handed = both
            .tick_with(step, || async {
                let on = comment(&rival, &c1, "between", "planner", &[me]).await;
                between.set(on.id).expect("one commit");
            })
            .await;
        both.log.push((step.to_owned(), handed));
        let between = between.get().expect("the hook ran").clone();
        both.settle("after the commit").await;
        assert!(
            both.log
                .iter()
                .any(|(_, events)| ids(events).contains(&between)),
            "the commit is handed over"
        );

        // A serve restart replays what was delivered and not received.
        both.restart(&work, &settings);
        let replayed = both.settle("a restart").await;
        assert!(!replayed.is_empty(), "something is replayed");
        assert!(replayed.iter().all(|e| e.replay), "{replayed:?}");
        assert!(
            !ids(&replayed).contains(&c2.id),
            "a received item is not replayed"
        );
        assert!(both.settle("quiet").await.is_empty());
        // The served serve ran the cursor: it kept, folded and read whole.
        let took = |path: fn(&CursorAdvance) -> bool| both.paths.iter().any(path);
        assert!(took(CursorAdvance::is_skip), "{format:?}: {:?}", both.paths);
        let folded = took(|a| matches!(a, CursorAdvance::Applied { .. }));
        assert!(folded, "{format:?}");
        assert!(took(|a| matches!(a, CursorAdvance::Full(_))), "{format:?}");
    }

    /// A re-parent line names a parent as a reader may see it now, and a decision ahead
    /// decides that as a column does.
    #[tokio::test]
    async fn a_re_parent_line_names_a_parent_a_decision_takes_private_only_as_private() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: names(&["orchestrator"]),
            })
            .await
            .expect("recipients");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let new = |key: &str| NewCard {
            key: key.to_owned(),
            author: author("orchestrator"),
            title: format!("SECRET {key}"),
            column: "ready".to_owned(),
            body: "b".to_owned(),
            to: Vec::new(),
        };
        let open = work.create_card(new("open"), &declared).await.expect("o");
        let hush = work.create_card(new("hush"), &declared).await.expect("h");
        let kid = work.create_card(new("kid"), &declared).await.expect("k");
        let other = work.create_card(new("oth"), &declared).await.expect("x");
        let board = hylla_work::Board::new(&work, &settings);
        let developer = author(hylla_work::DEVELOPER);
        board
            .reparent(&kid, &developer, Some(&hush.id))
            .await
            .expect("under hush");
        board
            .reparent(&other, &developer, Some(&open.id))
            .await
            .expect("under open");
        decided_ahead(&work, &settings, &hush).await;
        settings
            .board_column_set_private("done", true)
            .await
            .expect("private");

        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        let events = take(&mut watcher).await;
        let said = |card: &str| {
            events
                .iter()
                .find(|e| e.meta["card_id"] == card && e.meta["action"] == "reparented")
                .unwrap_or_else(|| panic!("{card}: {events:?}"))
                .content
                .clone()
        };
        assert_eq!(
            said("kid"),
            "developer changed kid \"SECRET kid\":\nPut under a private card."
        );
        assert!(!said("kid").contains(hush.id.as_str()));
        assert_eq!(
            said("oth"),
            "developer changed oth \"SECRET oth\":\nPut under “SECRET open”."
        );
    }

    /// The one line a private card sends, saying it went in, still goes when a decision
    /// is ahead on that card, and still by the key alone.
    #[tokio::test]
    async fn the_line_saying_a_card_went_in_goes_with_a_decision_ahead() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: names(&["orchestrator"]),
            })
            .await
            .expect("recipients");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let open = work
            .create_card(
                NewCard {
                    key: "o1".to_owned(),
                    author: author(hylla_work::DEVELOPER),
                    title: "SECRET o1".to_owned(),
                    column: "ready".to_owned(),
                    body: "secret body".to_owned(),
                    to: names(&["orchestrator"]),
                },
                &declared,
            )
            .await
            .expect("open");
        hylla_work::Board::new(&work, &settings)
            .place(&open, &author(hylla_work::DEVELOPER), "drafts", None)
            .await
            .expect("into drafts");
        settings
            .board_column_set_private("done", true)
            .await
            .expect("private");
        decided_ahead(&work, &settings, &open).await;

        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        let events = take(&mut watcher).await;
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(
            events[0].content,
            "developer changed o1 \"o1\":\nMoved from Ready to Drafts."
        );
    }

    /// A damaged decision on a card this reader's items are not on stops nothing it is
    /// sent. On a card they are on, nothing can say where that card is, so the poll fails
    /// loud and sends nothing.
    #[tokio::test]
    async fn a_damaged_decision_stops_only_the_reader_it_could_mislead() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let elsewhere = card(&work, "elsewhere", "developer", &[]).await;
        let mine = card(&work, "mine", "developer", &[]).await;
        let said = comment(&work, &mine, "my-words", "writer", &["orchestrator"]).await;
        decided_ahead(&work, &settings, &elsewhere).await;
        let path = dir.path().join("settings.db");
        assert_eq!(
            hylla_test_support::sqlite_fault::damage_with(
                &path,
                "UPDATE settings_decisions SET recipients = '[1]'",
            ),
            1,
            "one decision to damage"
        );
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings.clone()));
        let events = watcher.poll().await.expect("the damage is on another card");
        assert!(events.iter().any(|e| e.item == said.id), "{events:?}");

        decided_ahead(&work, &settings, &mine).await;
        assert_eq!(
            hylla_test_support::sqlite_fault::damage_with(
                &path,
                "UPDATE settings_decisions SET recipients = '[1]'",
            ),
            2,
            "both decisions damaged"
        );
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        let refused = watcher.poll().await;
        assert!(refused.is_err(), "{refused:?}");
    }

    /// A serve pinned to one card is sent nothing from another, so a damaged decision
    /// there stops nothing, though its items are in the head the scan reads.
    #[tokio::test]
    async fn a_damaged_decision_on_a_card_outside_the_pin_stops_no_delivery() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let mine = card(&work, "mine", "developer", &[]).await;
        let outside = card(&work, "outside", "developer", &[]).await;
        let said = comment(&work, &mine, "my-words", "writer", &["orchestrator"]).await;
        comment(&work, &outside, "out-words", "writer", &["orchestrator"]).await;
        decided_ahead(&work, &settings, &outside).await;
        assert_eq!(
            hylla_test_support::sqlite_fault::damage_with(
                &dir.path().join("settings.db"),
                "UPDATE settings_decisions SET recipients = '[1]'",
            ),
            1,
            "one decision to damage"
        );
        let mut watcher = Watcher::start(channel(Some("mine")), Arc::clone(&work), Some(settings));
        let events = watcher.poll().await.expect("the damage is outside the pin");
        let items: Vec<&NodeId> = events.iter().map(|e| &e.item).collect();
        assert_eq!(items, vec![&said.id], "{events:?}");
    }

    /// A card named by a line this reader is sent counts as much as the card the line is
    /// on: a pinned reader is told about its parent by what the decision there says, and
    /// a damaged decision there leaves nothing to say it by.
    #[tokio::test]
    async fn a_pinned_reader_goes_by_the_decision_on_a_parent_its_line_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: names(&["orchestrator"]),
            })
            .await
            .expect("recipients");
        let declared = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let new = |key: &str| NewCard {
            key: key.to_owned(),
            author: author("orchestrator"),
            title: format!("SECRET {key}"),
            column: "ready".to_owned(),
            body: "b".to_owned(),
            to: Vec::new(),
        };
        let hush = work.create_card(new("hush"), &declared).await.expect("h");
        let kid = work.create_card(new("kid"), &declared).await.expect("k");
        hylla_work::Board::new(&work, &settings)
            .reparent(&kid, &author(hylla_work::DEVELOPER), Some(&hush.id))
            .await
            .expect("under hush");
        decided_ahead(&work, &settings, &hush).await;
        settings
            .board_column_set_private("done", true)
            .await
            .expect("private");

        let mut watcher = Watcher::start(
            channel(Some("kid")),
            Arc::clone(&work),
            Some(settings.clone()),
        );
        let events = watcher.poll().await.expect("poll");
        let line = events
            .iter()
            .find(|e| e.meta["action"] == "reparented")
            .unwrap_or_else(|| panic!("{events:?}"));
        assert_eq!(
            line.content,
            "developer changed kid \"SECRET kid\":\nPut under a private card."
        );

        assert_eq!(
            hylla_test_support::sqlite_fault::damage_with(
                &dir.path().join("settings.db"),
                "UPDATE settings_decisions SET recipients = '[1]'",
            ),
            1,
            "one decision to damage"
        );
        let mut watcher = Watcher::start(channel(Some("kid")), Arc::clone(&work), Some(settings));
        let refused = watcher.poll().await;
        assert!(refused.is_err(), "{refused:?}");
    }

    /// A running session marks its name as connected when it starts and
    /// again once the mark is old, never on every poll; a pinned serve marks
    /// nothing.
    #[tokio::test]
    async fn a_running_session_marks_its_name_as_still_connected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        settings
            .setting_set(
                "board.identity.orch",
                &serde_json::json!({"uuid": "u-orch", "bound_at": "2026-01-01T00:00:00Z"}),
            )
            .await
            .expect("an old bind");
        let seen = |db: hylla_settings::SettingsDb| async move {
            db.board_identity("orch")
                .await
                .expect("read")
                .expect("bound")
                .last_seen
        };
        let channel = BoardChannel::new(Duration::from_millis(1), author("orch"), None);
        let mut watcher = Watcher::start(channel, Arc::clone(&work), Some(settings.clone()));
        watcher.mark_connected().await.expect("mark");
        let marked = seen(settings.clone()).await;
        assert!(marked.as_str() > "2026-01-01T00:00:00Z", "{marked}");
        settings
            .setting_set(
                "board.identity.orch",
                &serde_json::json!({"uuid": "u-orch", "bound_at": "2026-01-01T00:00:00Z",
                                    "last_seen": "2026-01-02T00:00:00Z"}),
            )
            .await
            .expect("reset");
        watcher.mark_connected().await.expect("mark again");
        assert_eq!(
            seen(settings.clone()).await,
            "2026-01-02T00:00:00Z",
            "no second mark within the hour"
        );
        watcher.marked = watcher
            .marked
            .and_then(|at| at.checked_sub(STILL_CONNECTED_EVERY));
        watcher.mark_connected().await.expect("mark when old");
        assert!(seen(settings.clone()).await.as_str() > "2026-01-02T00:00:00Z");

        let pinned = BoardChannel::new(
            Duration::from_millis(1),
            author("builder"),
            Some("c1".to_owned()),
        );
        let mut watcher = Watcher::start(pinned, Arc::clone(&work), Some(settings.clone()));
        watcher.mark_connected().await.expect("pinned");
        assert_eq!(
            settings.board_identity("builder").await.expect("read"),
            None
        );
    }

    /// The instructions name the queue only to a serve that can call it: not
    /// one whose scope drops it, and not one pinned to a card.
    #[test]
    fn the_queue_is_named_only_to_a_serve_offered_it() {
        let says = |channel: &BoardChannel, offered: bool| {
            channel.instructions(offered).contains("hylla_board_next")
        };
        let open = BoardChannel::new(Duration::from_millis(1), author("orch"), None);
        assert!(says(&open, true), "the control names it");
        assert!(!says(&open, false));
        let pinned = BoardChannel::new(
            Duration::from_millis(1),
            author("builder"),
            Some("c1".to_owned()),
        );
        assert!(!says(&pinned, true));
    }

    #[tokio::test]
    async fn recipient_projection_does_not_read_foreign_receipt_payloads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "foreign-receipts", "developer", &["orchestrator"]).await;
        for index in 0..100 {
            work.record_receipt(
                &on.id,
                &author(&format!("foreign-{index}")),
                ReceiptStage::Received,
            )
            .await
            .expect("foreign receipt");
        }
        let at = work.high_water().await.expect("pin");
        let before = work.reader_payload_row_count().expect("counter");
        let ids = work
            .recipient_ids_at(&names(&["orchestrator"]), at)
            .await
            .expect("projection");
        assert_eq!(ids, std::slice::from_ref(&on.id));
        let rows = work.reader_payload_row_count().expect("counter") - before;
        eprintln!("foreign receipt projection payload_rows={rows}");
        assert!(
            rows <= 2,
            "recipient projection read {rows} foreign receipt payloads"
        );
        let scope = hylla_model::Scope::Artifact(
            hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
        );
        let initial = work
            .storage()
            .work_receipt_projection_state(&scope)
            .await
            .expect("ready state");
        assert!(initial.ready);
        for index in 0..16 {
            comment(
                &work,
                &on,
                &format!("unrelated-{index}"),
                "developer",
                &["foreign"],
            )
            .await;
            let state = work
                .storage()
                .work_receipt_projection_state(&scope)
                .await
                .expect("ordinary write state");
            assert_eq!(state, initial, "ordinary comment must not require refresh");
            let before = work.reader_payload_row_count().expect("counter");
            let ids = work
                .recipient_ids_at(
                    &names(&["orchestrator"]),
                    work.high_water().await.expect("pin"),
                )
                .await
                .expect("pending after comment");
            assert_eq!(ids, std::slice::from_ref(&on.id));
            let rows = work.reader_payload_row_count().expect("counter") - before;
            assert!(rows <= 2, "comment {index} caused {rows} payload reads");
        }
    }

    #[tokio::test]
    async fn scoped_receipts_keep_alias_pins_and_malformed_routing_loud() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "receipt-routing", "developer", &["orchestrator"]).await;
        let before = work.high_water().await.expect("before");
        let written = work
            .record_receipt(&on.id, &author("old-reader"), ReceiptStage::Received)
            .await
            .expect("alias receipt");
        let after = work.high_water().await.expect("after");
        let aliases = names(&["orchestrator", "old-reader"]);
        assert_eq!(
            work.recipient_ids_at(&aliases, before)
                .await
                .expect("old pin"),
            std::slice::from_ref(&on.id)
        );
        assert!(
            work.recipient_ids_at(&aliases, after)
                .await
                .expect("alias received")
                .is_empty()
        );
        let scope = hylla_model::Scope::Artifact(
            hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
        );
        let original = work
            .storage()
            .get_node(&scope, &written.id)
            .await
            .expect("receipt row");
        let raw = original.core.content.as_deref().expect("payload");
        let mut cases = Vec::new();
        for routing in [
            serde_json::json!(42),
            serde_json::json!(null),
            serde_json::json!("foreign"),
        ] {
            let mut payload: serde_json::Value = serde_json::from_str(raw).expect("json");
            payload["receipt"]["to"] = routing;
            cases.push(payload.to_string());
        }
        let foreign = raw.replace("old-reader", "foreign");
        cases.push("{".to_owned());
        for (field, value) in [
            ("stage", serde_json::json!("unknown")),
            ("at", serde_json::json!("not-a-time")),
            ("unexpected", serde_json::json!(true)),
        ] {
            let mut payload: serde_json::Value =
                serde_json::from_str(&foreign).expect("foreign json");
            payload["receipt"][field] = value;
            cases.push(payload.to_string());
        }
        for author in ["", " foreign"] {
            let mut payload: serde_json::Value =
                serde_json::from_str(&foreign).expect("foreign json");
            payload["author"] = serde_json::json!(author);
            payload["receipt"]["to"] = serde_json::json!(author);
            cases.push(payload.to_string());
        }
        let record =
            serde_json::from_str::<serde_json::Value>(&foreign).expect("foreign json")["receipt"]
                .to_string();
        cases.push(format!(
            "{},\"receipt\":{record}}}",
            &foreign[..foreign.len() - 1]
        ));
        cases.push(format!(
            "{},\"author\":\"orchestrator\"}}",
            &foreign[..foreign.len() - 1]
        ));
        cases.push(foreign.replace(
            "\"to\":\"foreign\"",
            "\"to\":\"foreign\",\"to\":\"orchestrator\"",
        ));
        for (case, content) in cases.into_iter().enumerate() {
            let mut row = original.clone();
            row.core.content = Some(content);
            let at = Snapshot::committed(
                work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1,
            )
            .expect("next");
            row.version = hylla_model::SnapshotWindow::open(at);
            work.storage()
                .apply(hylla_model::ChangeSet {
                    scope: scope.clone(),
                    nodes: vec![row],
                    edges: Vec::new(),
                    evict_file_paths: Vec::new(),
                })
                .await
                .expect("corrupt routing");
            let result = work.recipient_ids_at(&aliases, at).await;
            assert!(
                matches!(&result, Err(WorkError::Corrupt { id, .. }) if id == &written.id),
                "case {case}: {result:?}"
            );
        }
    }

    /// A private column stops an item being sent, and delivery decides that only
    /// after selection has read the row. The real private set is in force here, so
    /// a broken row cannot pass as one this reader was never meant to see.
    #[tokio::test]
    async fn corrupt_comment_on_a_private_card_ends_the_poll_naming_the_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        settings
            .board_column_set_private("todo", true)
            .await
            .expect("private");
        let on = card(&work, "private-corrupt", "developer", &[]).await;
        let item = comment(&work, &on, "private-row", "developer", &["orchestrator"]).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), Some(settings));
        // A valid row sends nothing, so only the broken row can end the poll below.
        let valid = watcher.poll().await.expect("poll with a valid comment");
        assert!(valid.is_empty(), "{valid:?}");
        let scope = hylla_model::Scope::Artifact(
            hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
        );
        let mut row = work
            .storage()
            .get_node(&scope, &item.id)
            .await
            .expect("row");
        let at = Snapshot::committed(
            work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1,
        )
        .expect("next");
        row.version = hylla_model::SnapshotWindow::open(at);
        row.core.content = Some("not a payload".into());
        work.storage()
            .apply(hylla_model::ChangeSet {
                scope,
                nodes: vec![row],
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            })
            .await
            .expect("corrupt comment");
        let result = watcher.poll().await;
        assert!(
            matches!(
                &result,
                Err(BoardChannelError::Work(WorkError::Corrupt { id, .. })) if *id == item.id
            ),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn received_card_used_as_support_is_not_replayed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "received-support", "developer", &["orchestrator"]).await;
        work.record_receipt(&on.id, &author("orchestrator"), ReceiptStage::Received)
            .await
            .expect("received card");
        let live = comment(
            &work,
            &on,
            "live-on-received",
            "developer",
            &["orchestrator"],
        )
        .await;
        let mut watcher = Watcher::start(channel(None), work, None);
        let events = watcher.poll().await.expect("poll");
        assert_eq!(
            events.iter().map(|event| &event.item).collect::<Vec<_>>(),
            [&live.id]
        );
    }

    #[tokio::test]
    async fn unchanged_delivery_candidates_are_not_decoded_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "unrelated", "developer", &[]).await;
        for n in 0..24 {
            comment(
                &work,
                &on,
                &format!("old-{n}"),
                "developer",
                &["orchestrator"],
            )
            .await;
        }
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        let initial = watcher.poll().await.expect("initial");
        assert_eq!(initial.len(), 24, "addressed positive control");
        watcher
            .sent
            .extend(initial.into_iter().map(|event| event.item));
        let before = watcher.read.view().expect("retained view").decode_count();
        assert!(before >= 24, "initial decode positive control");
        work.record_receipt(&on.id, &author("other"), ReceiptStage::Received)
            .await
            .expect("receipt");
        assert!(watcher.poll().await.expect("refresh").is_empty());
        let after = watcher.read.view().expect("retained view").decode_count();
        assert_eq!(
            after, before,
            "a receipt must not decode unchanged candidate payloads"
        );
        let scope = hylla_model::Scope::Artifact(
            hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
        );
        let mut changed = work
            .storage()
            .get_node(&scope, &on.id)
            .await
            .expect("card row");
        let mut payload: serde_json::Value =
            serde_json::from_str(changed.core.content.as_deref().expect("payload")).expect("json");
        payload["body"] = serde_json::json!("changed context");
        changed.core.content = Some(payload.to_string());
        changed.version = hylla_model::SnapshotWindow::open(
            Snapshot::committed(
                work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1,
            )
            .expect("next"),
        );
        work.storage()
            .apply(hylla_model::ChangeSet {
                scope,
                nodes: vec![changed],
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            })
            .await
            .expect("change context");
        assert!(
            watcher
                .poll()
                .await
                .expect("changed context poll")
                .is_empty()
        );
        let view = watcher.read.view().expect("view");
        assert_eq!(
            view.node(&on.id).expect("current card").body,
            "changed context"
        );
        assert_eq!(
            view.decode_count(),
            after + 1,
            "only changed context is decoded"
        );
    }

    #[tokio::test]
    async fn recipient_view_refresh_refuses_without_changing_its_candidates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "scoped-refresh", "developer", &["orchestrator"]).await;
        let before = work.high_water().await.expect("pin");
        let mut scoped = work
            .recipient_head_at(&names(&["orchestrator"]), before)
            .await
            .expect("scoped");
        let mut full = work.head_at(before).await.expect("full");
        let live = comment(&work, &on, "new-scoped", "developer", &["orchestrator"]).await;
        let after = work.high_water().await.expect("new pin");
        assert!(
            matches!(
                scoped.refresh(&work, after).await,
                Err(WorkError::RecipientViewRefreshUnsupported)
            ),
            "scoped refresh must require rebuilding recipient selection"
        );
        assert_eq!(scoped.at(), before);
        assert!(!scoped.is_delivery_candidate(&live.id));
        assert!(scoped.node(&live.id).is_err());
        full.refresh(&work, after)
            .await
            .expect("full refresh control");
        assert!(full.node(&live.id).is_ok());
        let rebuilt = work
            .recipient_head_at(&names(&["orchestrator"]), after)
            .await
            .expect("rebuild");
        assert!(rebuilt.is_delivery_candidate(&live.id));
        assert!(rebuilt.node(&live.id).is_ok());
    }

    #[tokio::test]
    async fn a_delivery_view_refresh_keeps_its_pin_and_removes_deleted_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "target", "developer", &["orchestrator"]).await;
        let mut view = work.head().await.expect("initial view");
        let first = comment(&work, &on, "first", "developer", &["orchestrator"]).await;
        let pin = work.high_water().await.expect("pin");
        let later = comment(&work, &on, "later", "developer", &["orchestrator"]).await;
        assert!(view.refresh(&work, pin).await.expect("refresh") > 0);
        assert_eq!(view.at(), pin);
        assert_eq!(view.node(&first.id).expect("first").body, first.body);
        assert!(matches!(
            view.node(&later.id),
            Err(WorkError::Storage(
                hylla_storage::StorageError::NodeNotFound { .. }
            ))
        ));
        view.refresh(&work, work.high_water().await.expect("latest"))
            .await
            .expect("advance");
        assert_eq!(view.node(&later.id).expect("later").body, later.body);
        work.delete_card(&on).await.expect("delete card and thread");
        view.refresh(&work, work.high_water().await.expect("deletion pin"))
            .await
            .expect("deletion");
        let fresh = work.head().await.expect("fresh reference");
        assert_eq!(view.rows_read(), fresh.rows_read());
        for kind in [
            WorkNodeKind::Card,
            WorkNodeKind::Comment,
            WorkNodeKind::Receipt,
        ] {
            assert_eq!(view.ids_of(kind), fresh.ids_of(kind));
        }
        assert!(view.sources_into(&on.id, WorkEdgeKind::On).is_empty());
    }

    #[tokio::test]
    async fn recipient_context_hydration_uses_batched_reader_turns() {
        let dir = tempfile::tempdir().expect("fixture");
        let work = work(&dir).await;
        let mut expected = BTreeSet::new();
        for index in 0..100 {
            let on = card(&work, &format!("batch-card-{index}"), "developer", &[]).await;
            let item = comment(
                &work,
                &on,
                &format!("batch-item-{index}"),
                "developer",
                &["orchestrator"],
            )
            .await;
            expected.insert(item.id);
        }
        work.observe_reads(true).expect("reader observer");
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        let events = watcher.poll().await.expect("poll");
        let turns = work.observe_reads(false).expect("reader observer").len();
        assert_eq!(
            events
                .into_iter()
                .map(|event| event.item)
                .collect::<BTreeSet<_>>(),
            expected
        );
        assert!(
            turns <= 20,
            "recipient context used {turns} reader turns for 100 items"
        );
    }

    #[tokio::test]
    async fn a_channel_tick_does_not_load_unaddressed_threads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let target = card(&work, "target", "developer", &["orchestrator"]).await;
        let unrelated = card(&work, "unrelated", "developer", &[]).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        let events = take(&mut watcher).await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].item, target.id, "addressed-item positive control");
        assert!(watcher.poll().await.expect("receipt feedback").is_empty());
        let mut costs = Vec::new();
        for batch in 0..2 {
            for n in 0..24 {
                comment(
                    &work,
                    &unrelated,
                    &format!("unaddressed-{batch}-{n}"),
                    "developer",
                    &[],
                )
                .await;
            }
            assert!(watcher.poll().await.expect("unaddressed write").is_empty());
            costs.push(watcher.rows_read());
        }
        assert_eq!(
            costs[1], costs[0],
            "equal-size delivery deltas must not reload retained thread history"
        );
    }

    #[tokio::test]
    async fn single_card_read_does_not_map_unrelated_thread_payloads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let writer = work(&dir).await;
        let target = card(&writer, "target", "developer", &[]).await;
        comment(&writer, &target, "target-comment", "developer", &[]).await;
        let unrelated = card(&writer, "unrelated", "developer", &[]).await;
        let reader = work(&dir).await;
        let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("corpus");
        let server = crate::HyllaServer::new(crate::ScopeBinding::unrestricted(), Arc::new(corpus))
            .with_notify(hylla_config::NotifyConfig::Disabled)
            .with_work(Arc::into_inner(work(&dir).await).expect("sole handle"));
        let before = reader.reader_payload_row_count().expect("owned observer");
        let head = reader.head().await.expect("whole-head positive control");
        assert!(reader.reader_payload_row_count().expect("observer") > before);
        assert!(head.node(&target.id).is_ok());
        let measure = || async {
            let work = server.work.as_ref().expect("work");
            let before = work.reader_payload_row_count().expect("observer");
            let dto = server
                .run_card_get(crate::tools::card::CardGetParams {
                    card_id: "target".to_owned(),
                    include_threads: Some(true),
                    ..Default::default()
                })
                .await
                .expect("target read");
            assert_eq!(dto.comments.len(), 1, "target thread is retained");
            work.reader_payload_row_count().expect("observer") - before
        };
        let baseline = measure().await;
        for n in 0..24 {
            comment(
                &writer,
                &unrelated,
                &format!("unrelated-{n}"),
                "developer",
                &[],
            )
            .await;
        }
        let grown = measure().await;
        assert_eq!(
            grown, baseline,
            "unrelated thread growth must not map more full payload rows"
        );
    }

    /// The prepared fixture outlives one test run, since its chunks are built
    /// by separate runs, so whoever runs the probe declares where it lives.
    fn board_timing_fixture() -> std::path::PathBuf {
        std::env::var_os("HYLLA_MEASURE_FIXTURE_DIR")
            .expect("HYLLA_MEASURE_FIXTURE_DIR names the fixture directory")
            .into()
    }

    #[tokio::test]
    #[ignore = "explicit bounded fixture preparation"]
    async fn prepare_board_read_measurement_chunk() {
        let start: usize = std::env::var("HYLLA_MEASURE_CHUNK_START")
            .expect("chunk start")
            .parse()
            .expect("chunk start number");
        let end = (start + 300).min(2700);
        assert!(
            start < 2700 && start.is_multiple_of(300),
            "declared 300-card chunk"
        );
        let root = board_timing_fixture();
        let root = root.as_path();
        std::fs::create_dir_all(root).expect("owned fixture directory");
        let progress = root.join("completed-cards");
        let completed: usize = match std::fs::read_to_string(&progress) {
            Ok(value) => value.parse().expect("fixture progress number"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
            Err(error) => panic!("fixture progress: {error}"),
        };
        assert_eq!(
            completed, start,
            "chunks must finish in order; partial writes fail loudly"
        );
        let path = Utf8PathBuf::from_path_buf(root.join("work.db")).expect("utf8");
        let writer = WorkGraph::open_at(&path, &cascade())
            .await
            .expect("fixture work");
        let settings_path = Utf8PathBuf::from_path_buf(root.join("settings.db")).expect("utf8");
        let settings = hylla_settings::SettingsDb::open(&settings_path)
            .await
            .expect("fixture settings");
        hylla_work::board_columns(&settings)
            .await
            .expect("seed columns");
        settings
            .vocab_column_declare("todo", 99)
            .await
            .expect("fixture column");
        let control = hylla_work::Board::new(&writer, &settings);
        let started = std::time::Instant::now();
        for n in start..end {
            let on = card(&writer, &format!("card-{n}"), "developer", &[]).await;
            for entry in 0..10 + n % 31 {
                comment(&writer, &on, &format!("old-{n}-{entry}"), "developer", &[]).await;
            }
            if n % 2 == 0 {
                control
                    .archive(&on, &author("developer"), true)
                    .await
                    .expect("archive");
            }
        }
        eprintln!(
            "BOARD_FIXTURE_CHUNK start={start} end={end} elapsed_us={}",
            started.elapsed().as_micros()
        );
        drop(settings);
        drop(writer);
        std::fs::write(progress, end.to_string()).expect("completed fixture chunk");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "explicit throwaway board measurement"]
    async fn measure_board_read_amplification() {
        let sizes: Vec<usize> = std::env::var("HYLLA_MEASURE_BOARD_SIZES")
            .expect("HYLLA_MEASURE_BOARD_SIZES")
            .split(',')
            .map(|n| n.parse().expect("card count"))
            .collect();
        let history: usize = std::env::var("HYLLA_MEASURE_BOARD_THREADS")
            .expect("HYLLA_MEASURE_BOARD_THREADS")
            .parse()
            .expect("thread count per card");
        let mixed = std::env::var("HYLLA_MEASURE_BOARD_MIXED").is_ok();
        for size in sizes {
            assert!(size > 0, "fixture needs a target card");
            let dir = tempfile::tempdir().expect("tempdir");
            let prepared = std::env::var_os("HYLLA_MEASURE_PREPARED").is_some();
            if prepared {
                assert_eq!(size, 2700);
                let root = board_timing_fixture();
                let root = root.as_path();
                assert_eq!(
                    std::fs::read_to_string(root.join("completed-cards"))
                        .expect("prepared progress"),
                    "2700"
                );
                for name in ["work.db", "settings.db"] {
                    let wal = root.join(format!("{name}-wal"));
                    match std::fs::metadata(&wal) {
                        Ok(metadata) => {
                            assert_eq!(metadata.len(), 0, "fixture has uncheckpointed WAL")
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => panic!("fixture WAL metadata: {error}"),
                    }
                    std::fs::copy(root.join(name), dir.path().join(name))
                        .expect("isolated fixture copy");
                }
            }
            let writer = work(&dir).await;
            let settings = polling_settings(&dir).await;
            let control = hylla_work::Board::new(&writer, &settings);
            let mut target = None;
            if !prepared {
                let setup_started = std::time::Instant::now();
                for n in 0..size {
                    let mut on = card(&writer, &format!("card-{n}"), "developer", &[]).await;
                    let entries = if mixed { 10 + n % 31 } else { history };
                    for entry in 0..entries {
                        comment(&writer, &on, &format!("old-{n}-{entry}"), "developer", &[]).await;
                    }
                    if mixed && n % 2 == 0 {
                        on = control
                            .archive(&on, &author("developer"), true)
                            .await
                            .expect("archive");
                    }
                    target = Some(on);
                    if (n + 1) % 300 == 0 || n + 1 == size {
                        eprintln!(
                            "BOARD_PAIRED_SETUP cards={} elapsed_us={}",
                            n + 1,
                            setup_started.elapsed().as_micros()
                        );
                    }
                }
            } else {
                let head = writer.head().await.expect("prepared head");
                let key = format!("card-{}", size - 1);
                let id = head
                    .ids_of(WorkNodeKind::Card)
                    .into_iter()
                    .find(|id| head.key(id).expect("card key") == key)
                    .expect("target id");
                target = Some(head.node(&id).expect("prepared target"));
            }
            let target = target.expect("target");
            for readers in [1, 8, 20] {
                let mut watchers = Vec::new();
                for _ in 0..readers {
                    watchers.push(Watcher::start(channel(None), work(&dir).await, None));
                }
                let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
                    .await
                    .expect("corpus");
                let server =
                    crate::HyllaServer::new(crate::ScopeBinding::unrestricted(), Arc::new(corpus))
                        .with_notify(hylla_config::NotifyConfig::Disabled)
                        .with_work(Arc::into_inner(work(&dir).await).expect("sole work handle"));
                let mut card_samples = Vec::new();
                for sample in 0..7 {
                    let mut answers = Vec::new();
                    for broad in if sample % 2 == 0 {
                        [true, false]
                    } else {
                        [false, true]
                    } {
                        let work = server.work.as_ref().expect("work reader");
                        let before = work.reader_payload_row_count().expect("observer");
                        let started = std::time::Instant::now();
                        let answer = if broad {
                            server
                                .card_get_broad_measurement(&format!("card-{}", size - 1))
                                .await
                                .expect("broad card")
                        } else {
                            server
                                .run_card_get(crate::tools::card::CardGetParams {
                                    card_id: format!("card-{}", size - 1),
                                    include_threads: Some(true),
                                    ..Default::default()
                                })
                                .await
                                .expect("narrow card")
                        };
                        let elapsed = started.elapsed().as_micros();
                        let mapped = work.reader_payload_row_count().expect("observer") - before;
                        answers.push(serde_json::to_value(answer).expect("card DTO"));
                        if sample > 0 {
                            card_samples.push(serde_json::json!({"sample": sample, "broad": broad,
                                "elapsed_us": elapsed, "payload_rows": mapped}));
                        }
                    }
                    assert_eq!(answers[0], answers[1], "same fixture card response");
                }
                eprintln!(
                    "BOARD_PAIRED_CARD {}",
                    serde_json::json!({
                    "cards": size, "readers": readers, "samples": card_samples,
                    "warmup_pairs": 1, "transport": "actual handler, no stdio"})
                );
                let start = std::time::Instant::now();
                let card_read = server
                    .run_card_get(crate::tools::card::CardGetParams {
                        card_id: format!("card-{}", size - 1),
                        include_threads: Some(true),
                        ..Default::default()
                    })
                    .await
                    .expect("single card");
                let card_us = start.elapsed().as_micros();
                std::hint::black_box(card_read);
                let reader = work(&dir).await;
                let mut retained = reader.head().await.expect("channel warmup");
                let mut channel_samples = Vec::new();
                for sample in 0..7 {
                    comment(
                        &writer,
                        &target,
                        &format!("paired-channel-{readers}-{sample}"),
                        "developer",
                        &["orchestrator"],
                    )
                    .await;
                    let pin = writer.high_water().await.expect("channel pin");
                    let mut expected = None;
                    for broad in if sample % 2 == 0 {
                        [true, false]
                    } else {
                        [false, true]
                    } {
                        let before = reader.reader_payload_row_count().expect("observer");
                        let started = std::time::Instant::now();
                        let mut head = if broad {
                            reader.head_at(pin).await.expect("broad channel head")
                        } else {
                            let mut next = retained.clone();
                            next.refresh(&reader, pin).await.expect("channel refresh");
                            next
                        };
                        let events = due_events(
                            &mut head,
                            &channel(None),
                            &["orchestrator".into()],
                            &HashSet::new(),
                            &BTreeSet::new(),
                            &DecisionsAhead::default(),
                        )
                        .await
                        .expect("channel events");
                        let elapsed = started.elapsed().as_micros();
                        let mapped = reader.reader_payload_row_count().expect("observer") - before;
                        if let Some(expected) = &expected {
                            assert_eq!(&events, expected, "same fixture channel response");
                        } else {
                            expected = Some(events);
                        }
                        if sample > 0 {
                            channel_samples
                                .push(serde_json::json!({"sample": sample, "broad": broad,
                                "elapsed_us": elapsed, "payload_rows": mapped}));
                        }
                    }
                    retained
                        .refresh(&reader, pin)
                        .await
                        .expect("advance warm state");
                }
                eprintln!(
                    "BOARD_PAIRED_CHANNEL {}",
                    serde_json::json!({
                    "cards": size, "readers": readers, "samples": channel_samples,
                    "warmup_pairs": 1, "transport": "head read plus real due_events, no stdio"})
                );
                let start = std::time::Instant::now();
                let head = writer.head().await.expect("head");
                let head_us = start.elapsed().as_micros();
                let rows = head.rows_read();
                drop(head);
                for phase in ["initial", "receipt", "comment"] {
                    if phase == "receipt" {
                        writer
                            .record_receipt(
                                &target.id,
                                &author(&format!("receipt-{readers}")),
                                ReceiptStage::Received,
                            )
                            .await
                            .expect("receipt");
                    } else if phase == "comment" {
                        comment(
                            &writer,
                            &target,
                            &format!("new-{readers}"),
                            "developer",
                            &["orchestrator"],
                        )
                        .await;
                    }
                    let start = std::time::Instant::now();
                    let mut joins = tokio::task::JoinSet::new();
                    for mut watcher in watchers.drain(..) {
                        watcher.work.observe_reads(true).expect("owned reader");
                        joins.spawn(async move {
                            let before = watcher.work.reader_timing().expect("file timing");
                            let start = std::time::Instant::now();
                            let events = watcher.poll().await.expect("poll");
                            let elapsed = start.elapsed().as_micros();
                            let after = watcher.work.reader_timing().expect("file timing");
                            let timing =
                                (after.0 - before.0, after.1 - before.1, after.2 - before.2);
                            (watcher, elapsed, events.len(), timing)
                        });
                    }
                    let mut samples = Vec::new();
                    let mut boundaries = Vec::new();
                    while let Some(result) = joins.join_next().await {
                        let (watcher, elapsed, events, timing) = result.expect("reader task");
                        let intervals: Vec<_> = watcher
                            .work
                            .observe_reads(false)
                            .expect("owned reader")
                            .into_iter()
                            .map(|(begin, end)| {
                                (
                                    begin.duration_since(start).as_nanos(),
                                    end.duration_since(start).as_nanos(),
                                )
                            })
                            .collect();
                        for &(begin, end) in &intervals {
                            boundaries.push((begin, 1_i32));
                            boundaries.push((end, -1_i32));
                        }
                        samples.push(serde_json::json!({"operation_count": intervals.len(), "server_us": elapsed, "rows": watcher.rows_read(), "events": events,
                            "head_us": watcher.stages_us[0], "scan_us": watcher.stages_us[1],
                            "gate_ns": timing.0, "blocking_queue_ns": timing.1, "sql_operation_ns": timing.2}));
                        watchers.push(watcher);
                    }
                    boundaries.sort();
                    let mut active = 0_i32;
                    let mut max_overlap = 0_i32;
                    for (_, change) in boundaries {
                        active += change;
                        max_overlap = max_overlap.max(active);
                    }
                    eprintln!(
                        "BOARD_MEASURE {}",
                        serde_json::json!({
                            "cards": size, "threads_per_card": history, "mixed": mixed, "readers": readers,
                            "phase": phase, "head_us": head_us, "head_rows": rows, "single_card_us": card_us,
                            "batch_us": start.elapsed().as_micros(), "max_overlapping_operations": max_overlap, "samples": samples,
                            "transport": "none; separate real work handles, not stdio serves"
                        })
                    );
                }
            }
        }
    }

    /// How many rows one look at the board reads, at n, 2n and 4n items.
    /// Shown, never gated on.
    #[tokio::test]
    async fn rows_read_per_scan_are_shown() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let on = card(&work, "c1", "orchestrator", &[]).await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work), None);
        let mut written = 0;
        for n in [25, 50, 100] {
            while written < n {
                comment(
                    &work,
                    &on,
                    &format!("c{written}"),
                    "developer",
                    &["orchestrator"],
                )
                .await;
                written += 1;
            }
            take(&mut watcher).await;
            eprintln!("BOARD_SCAN items={n} rows_read={}", watcher.rows_read());
        }
    }

    fn failed_send(error: Box<dyn std::error::Error + Send + Sync>) -> BoardChannelError {
        BoardChannelError::Send(ServiceError::TransportSend(
            rmcp::transport::DynamicTransportError::from_parts(
                "rmcp::transport::async_rw::AsyncRwTransport<Stdin, Stdout>",
                std::any::TypeId::of::<()>(),
                error,
            ),
        ))
    }

    /// A failed `work.db` or `settings.db` read leaves one line: the cause's own words once, its
    /// line breaks folded, nothing chained after it, and the way back at the end.
    #[test]
    fn a_failed_db_says_its_cause_once_on_one_line() {
        let hint = "; the serve ends so the session can reconnect (/mcp)";
        let work = BoardChannelError::from(WorkError::BadNotice {
            reason: "first line\n   second\tline ".to_owned(),
        });
        assert_eq!(
            work.to_string(),
            format!(
                "board channel could not use work.db: bell notice refused: first line second \
                 line{hint}"
            )
        );
        assert!(
            std::error::Error::source(&work).is_none(),
            "a chained cause prints again"
        );
        assert!(matches!(
            work,
            BoardChannelError::Work(WorkError::BadNotice { .. })
        ));

        let settings = BoardChannelError::from(hylla_settings::SettingsError::CorruptRow(
            "settings `board.aliases`:\ninvalid".to_owned(),
        ));
        assert_eq!(
            settings.to_string(),
            format!(
                "board channel could not read settings.db: stored row failed to reconstruct a \
                 valid value: settings `board.aliases`: invalid{hint}"
            )
        );
        assert!(
            std::error::Error::source(&settings).is_none(),
            "a chained cause prints again"
        );
        assert!(matches!(
            settings,
            BoardChannelError::Settings(hylla_settings::SettingsError::CorruptRow(_))
        ));
    }

    /// The line a failed send leaves names the system's reason once, wherever in the transport's
    /// error it sits, never the transport's type names, and ends with the way back.
    #[test]
    fn a_failed_send_says_its_cause_once_in_plain_words() {
        #[derive(Debug, thiserror::Error)]
        #[error("codec::Error<io>: {0}")]
        struct Wrapped(#[source] std::io::Error);

        let hint = "; the serve ends so the session can reconnect (/mcp)";
        let bare = failed_send(Box::new(std::io::Error::from(
            std::io::ErrorKind::BrokenPipe,
        )));
        assert_eq!(
            bare.to_string(),
            format!("board channel could not send an event: broken pipe{hint}")
        );
        assert!(
            std::error::Error::source(&bare).is_none(),
            "a chained cause prints again"
        );
        let wrapped = failed_send(Box::new(Wrapped(std::io::Error::from(
            std::io::ErrorKind::ConnectionReset,
        ))));
        assert_eq!(
            wrapped.to_string(),
            format!("board channel could not send an event: connection reset{hint}")
        );
        let opaque = failed_send("rmcp::Opaque<T>".into());
        assert_eq!(
            opaque.to_string(),
            format!(
                "board channel could not send an event: the client's connection refused the \
                 write{hint}"
            )
        );
        let other = BoardChannelError::Send(ServiceError::UnexpectedResponse);
        assert_eq!(
            other.to_string(),
            format!("board channel could not send an event: Unexpected response type{hint}")
        );
    }

    /// An agent must not read, in an answered automatic question's words, card
    /// text the person replaced while the card was in the person's own column:
    /// the words the person sent are the current ones, and
    /// the reply must be the one an id that never existed gets.
    #[tokio::test]
    async fn an_answered_questions_words_name_no_text_written_while_the_card_was_private() {
        for private_answer in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let work = work(&dir).await;
            let settings = polling_settings(&dir).await;
            let on = card(&work, "qwords-leak", "orchestrator", &["reviewer"]).await;
            let limits = WorkLimits::resolve(&cascade()).unwrap();
            let question = work
                .ask_about_card(&on, author("orchestrator"), &limits, None)
                .await
                .unwrap();
            // The person moves the card into their own column and edits its text
            // there, answers the question, replaces the text again, then moves the
            // card back out. The pre-answer text was written while the card was
            // theirs alone, so an agent must not read it.
            let private_card = {
                let board = hylla_work::Board::new(&work, &settings);
                board
                    .place(&on, &author("orchestrator"), "drafts", None)
                    .await
                    .unwrap()
            };
            assert_eq!(private_card.column.as_deref(), Some("drafts"));
            assert_ne!(private_card.uuid, on.uuid);
            let private_card = if private_answer {
                private_card
            } else {
                hylla_work::Board::new(&work, &settings)
                    .place(&private_card, &author("orchestrator"), "todo", None)
                    .await
                    .expect("public again before the text write")
            };
            let edited_in_private = {
                let board = hylla_work::Board::new(&work, &settings);
                board
                    .edit(
                        &private_card,
                        &author("orchestrator"),
                        Some("Drafts-only title".into()),
                        Some("Drafts-only words".into()),
                        &limits,
                    )
                    .await
                    .unwrap()
            };
            let answer = work
                .answer_addressed(
                    &question,
                    author("orchestrator"),
                    "yes",
                    vec!["reviewer".to_owned()],
                )
                .await
                .unwrap();
            let replaced = {
                let board = hylla_work::Board::new(&work, &settings);
                board
                    .edit(
                        &edited_in_private,
                        &author("orchestrator"),
                        Some("Sent title".into()),
                        Some("Sent words".into()),
                        &limits,
                    )
                    .await
                    .unwrap()
            };
            let board = hylla_work::Board::new(&work, &settings);
            let sent = board
                .place(&replaced, &author("orchestrator"), "todo", None)
                .await
                .unwrap();
            assert_eq!(sent.column.as_deref(), Some("todo"));
            assert_eq!(sent.body, "Sent words");

            let mut head = work.head().await.unwrap();
            let mut cards = std::collections::BTreeSet::new();
            cards.insert(on.id.clone());
            let decided = DecisionsAhead::read_on_cards(&work, &head, &settings, &cards)
                .await
                .unwrap();
            let private_columns = hylla_work::board_columns(&settings)
                .await
                .expect("columns")
                .private();
            let events = due_events(
                &mut head,
                &channel(None),
                &["reviewer".to_owned()],
                &Default::default(),
                &private_columns,
                &decided,
            )
            .await
            .expect("events");
            let answer_events: Vec<&ChannelEvent> = events
                .iter()
                .filter(|event| {
                    event.content.starts_with("orchestrator answered")
                        && event.meta.contains_key("answer_id")
                })
                .collect();
            assert!(
                !answer_events.is_empty(),
                "the answer must reach its addressed reader: {events:?}"
            );
            for event in answer_events {
                assert_eq!(event.meta["answer_id"], answer.id.to_string());
                let expected = if private_answer {
                    "Sent words"
                } else {
                    "Drafts-only words"
                };
                assert!(
                    event.content.contains(expected),
                    "private answer: {private_answer}: {}",
                    event.content
                );
                let expected_title = if private_answer {
                    "Sent title"
                } else {
                    "Drafts-only title"
                };
                assert!(event.content.contains(expected_title), "{}", event.content);
            }
            if private_answer {
                let whole = format!("{events:?}");
                assert!(!whole.contains("Drafts-only"), "{whole}");
            }
        }
    }

    /// An agent must not read, in an answered automatic question's words, card
    /// text the person wrote while the card was in the person's own column,
    /// even though the version the answer found was written by
    /// a later write that changed no text — a pin here. The write that produced
    /// that version carries no text mark, so the mark that decides is the one
    /// the text's own private write left.
    #[tokio::test]
    async fn an_answered_questions_words_name_no_text_from_a_private_edit_a_later_text_free_write_carries()
     {
        let dir = tempfile::tempdir().unwrap();
        let work = work(&dir).await;
        let settings = polling_settings(&dir).await;
        let on = card(&work, "qwords-pin", "orchestrator", &[]).await;
        // A neighbour in the column, so the card has a place to change.
        card(&work, "qwords-pin-neighbour", "orchestrator", &[]).await;
        let limits = WorkLimits::resolve(&cascade()).unwrap();
        let question = work
            .ask_about_card(&on, author("orchestrator"), &limits, None)
            .await
            .unwrap();
        let private_card = {
            let board = hylla_work::Board::new(&work, &settings);
            board
                .place(&on, &author("orchestrator"), "drafts", None)
                .await
                .unwrap()
        };
        assert_eq!(private_card.column.as_deref(), Some("drafts"));
        assert_ne!(private_card.uuid, on.uuid);
        // The person edits the text only, then writes something that touches no
        // text. The version the answer finds is the pin's, so a check keyed on
        // the producing write sees no mark and would leak the text.
        let edited_in_private = {
            let board = hylla_work::Board::new(&work, &settings);
            board
                .edit(
                    &private_card,
                    &author("orchestrator"),
                    None,
                    Some("Drafts-only words".into()),
                    &limits,
                )
                .await
                .unwrap()
        };
        let pinned = {
            let board = hylla_work::Board::new(&work, &settings);
            board
                .pin(&edited_in_private, &author("orchestrator"), true)
                .await
                .unwrap()
        };
        // Metadata writes must not replace the authority of the text write.
        let pinned = {
            let board = hylla_work::Board::new(&work, &settings);
            let neighbour = work
                .node(
                    &work
                        .id_for(WorkNodeKind::Card, "qwords-pin-neighbour")
                        .unwrap(),
                )
                .await
                .unwrap();
            board
                .place(&neighbour, &author("orchestrator"), "drafts", None)
                .await
                .expect("neighbour in Drafts");
            let mut shown = board
                .set_recipients(&pinned, &author("orchestrator"), vec!["planner".to_owned()])
                .await
                .expect("readdressed while private");
            let mut reordered = false;
            for position in [1, 0] {
                let moved = board
                    .place_outcome(&shown, &author("orchestrator"), "drafts", Some(position))
                    .await
                    .expect("reordered while private");
                shown = moved.card;
                reordered |= moved.changed;
                if reordered {
                    break;
                }
            }
            assert!(reordered, "the card must change place in its column");
            shown
        };
        // A private answer-time column would hide the text before its write key is checked.
        let public = hylla_work::Board::new(&work, &settings)
            .place(&pinned, &author("orchestrator"), "todo", None)
            .await
            .expect("send private-era text before answering");
        assert_ne!(public.uuid, edited_in_private.uuid);
        assert_eq!(public.body, "Drafts-only words");
        let answer = work
            .answer_addressed(
                &question,
                author("orchestrator"),
                "yes",
                vec!["reviewer".to_owned()],
            )
            .await
            .unwrap();
        let answer_version = work.node_version(&answer.id).await.expect("stored answer");
        let before = Snapshot::new(answer_version.window.snapshot_start.value() - 1);
        let history = work.history(&on.id).await.expect("stored card versions");
        let edited_version = history
            .iter()
            .find(|version| version.node.uuid == edited_in_private.uuid)
            .expect("stored text edit");
        let answer_time = history
            .iter()
            .find(|version| {
                version.window.snapshot_start <= before
                    && version.window.snapshot_end.is_none_or(|end| before < end)
            })
            .expect("card version at answer minus one");
        assert!(
            answer_time.window.snapshot_start > edited_version.window.snapshot_start,
            "the answer must read a later producer than the text edit"
        );
        assert_eq!(answer_time.node.title, edited_version.node.title);
        assert_eq!(answer_time.node.body, edited_version.node.body);
        let historical = work.card_at(&on.id, before).await.unwrap().unwrap();
        assert_eq!(historical.node.uuid, answer_time.node.uuid);
        assert_eq!(historical.column.as_deref(), Some("todo"));
        let pinned = hylla_work::Board::new(&work, &settings)
            .place(&public, &author("orchestrator"), "drafts", None)
            .await
            .expect("private again before replacement");
        let replaced = {
            let board = hylla_work::Board::new(&work, &settings);
            board
                .edit(
                    &pinned,
                    &author("orchestrator"),
                    Some("Sent title".into()),
                    Some("Sent words".into()),
                    &limits,
                )
                .await
                .unwrap()
        };
        let board = hylla_work::Board::new(&work, &settings);
        let sent = board
            .place(&replaced, &author("orchestrator"), "todo", None)
            .await
            .unwrap();
        assert_eq!(sent.column.as_deref(), Some("todo"));
        assert_eq!(sent.body, "Sent words");

        let mut head = work.head().await.unwrap();
        let mut cards = std::collections::BTreeSet::new();
        cards.insert(on.id.clone());
        let decided = DecisionsAhead::read_on_cards(&work, &head, &settings, &cards)
            .await
            .unwrap();
        let private_columns = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .private();
        let events = due_events(
            &mut head,
            &channel(None),
            &["reviewer".to_owned()],
            &Default::default(),
            &private_columns,
            &decided,
        )
        .await
        .expect("events");
        let answer_events: Vec<&ChannelEvent> = events
            .iter()
            .filter(|event| {
                event.content.starts_with("orchestrator answered")
                    && event.meta.contains_key("answer_id")
            })
            .collect();
        assert!(
            !answer_events.is_empty(),
            "the answer must reach its addressed reader: {events:?}"
        );
        for event in answer_events {
            assert_eq!(event.meta["answer_id"], answer.id.to_string());
            assert!(event.content.contains("Sent words"), "{}", event.content);
            assert!(event.content.contains("Sent title"), "{}", event.content);
            assert!(
                !event.content.contains("Drafts-only"),
                "pre-answer text written while the card was private reached an agent: {}",
                event.content
            );
        }
    }
}
