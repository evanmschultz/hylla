//! One search over the board: which cards, by column and by state, and which
//! of them match words, meaning, or both, answered by one call.
//!
//! The board is read at one pinned write, so every filter, every match and
//! every page sees the same board. A queryless search with a page size or a
//! listing token reads a range of a listing: one place row per card, then
//! only the rows of the cards that range returns. A search with whole
//! keywords alone, and no filter on Waiting, reads every card's compact facts
//! and then only the threads of the cards it matches or returns: its cost
//! follows its answer, not the board. Every other search reads the whole board
//! ([`WorkGraph::head`]): meaning ranks every piece of text, a last word still
//! being typed is matched against every word on the board, and Waiting needs
//! every card's questions.
//!
//! The legs are the corpus query's own (`hylla-search`), so a board search
//! and a corpus search rank alike, and both read only their own scope: the
//! board's `work.db` artifact and branch, at the board's pinned write.
//!
//! KEYWORD is the corpus keyword search over every piece of card text: the
//! card's title and body, its comments, questions, answers and outcomes, and
//! the names of files attached to any of them. That index also holds each
//! row's stored metadata (author, ids), so a hit counts only when a query word
//! is in the text itself. A hit on metadata alone is counted in the report and
//! never returned. The last word, while nothing follows it, matches any word
//! it begins, so a search typed a letter at a time finds as it goes.
//!
//! VECTOR ranks every card by its nearest piece of text, each piece its own
//! embedded unit, and returns only cards at or above the similarity threshold
//! declared for the model: each model scores on its own scale, so no one
//! number fits them all. Only current-declaration published vectors rank.
//! Durable work prepares saved text; search embeds only its query, so a slow
//! provider cannot put item preparation on a board read's critical path.
//!
//! MIXED is the corpus fusion stage over both legs as above, the threshold
//! included: each card's best keyword and best vector score is put on the one
//! declared range, then averaged by the declared leg weights.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::{NonZeroU32, NonZeroUsize};

use hylla_llm::EmbedOutcome;
use hylla_model::{
    ArtifactRef, BaseScale, Cursor, Edge, MatchTier, NodeId, PositiveWeight, Scope, SearchHit,
    SearchQuery, Snapshot, SnapshotPredicate, UnitWeight, VectorSearchMode,
};
use hylla_search::Normalized;
use hylla_settings::SettingsDb;
use hylla_storage::WorkCardPlace;
use serde::{Deserialize, Serialize};

use crate::settings_request::DecisionsAhead;

use crate::embed::BoardVectors;
use crate::head::WorkHead;
use crate::{WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};

/// A state a card is in. A card is in every state that holds for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardState {
    /// On the board: not archived.
    Active,
    /// Hidden from the default board read; still stored and searchable.
    Archived,
    /// Carries a question nobody has answered: the "Waiting on you" state.
    Waiting,
}

/// How a mixed search fuses its two rankings: the corpus fusion stage's leg
/// weights and the declared range both legs are put on first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixedWeights {
    /// How much the keyword ranking counts.
    pub keyword: UnitWeight,
    /// How much the meaning ranking counts.
    pub vector: UnitWeight,
    /// Top of the shared range (`weights.base_scale`).
    pub base_scale: BaseScale,
    /// The keyword relevance that lands at half of `base_scale`
    /// (`weights.relevance_half_saturation`).
    pub relevance_half_saturation: PositiveWeight,
}

/// What a search asks of the text, if anything.
#[derive(Debug, Clone, PartialEq)]
pub enum BoardQuery {
    /// Full-text match on any word.
    Keyword(String),
    /// Nearest meaning, through board embeddings.
    Vector(String),
    /// Both, fused by the corpus fusion stage under the declared weights.
    Mixed {
        /// The query text.
        text: String,
        /// The leg weights and the range they are fused on.
        weights: MixedWeights,
    },
}

impl BoardQuery {
    fn text(&self) -> &str {
        match self {
            Self::Keyword(t) | Self::Vector(t) | Self::Mixed { text: t, .. } => t,
        }
    }

    /// Whether this query needs board embeddings.
    #[must_use]
    pub fn needs_vectors(&self) -> bool {
        !matches!(self, Self::Keyword(_))
    }
}

/// How a query's text is matched, as a caller names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    /// Any query word in the text, ranked by relevance.
    Keyword,
    /// Nearest meaning, through board embeddings.
    Vector,
    /// Both rankings, fused by their declared weights.
    Mixed,
}

impl SearchMode {
    /// Every mode, keyword first.
    pub const ALL: [Self; 3] = [Self::Keyword, Self::Vector, Self::Mixed];

    /// The wire spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keyword => "keyword",
            Self::Vector => "vector",
            Self::Mixed => "mixed",
        }
    }

    /// Whether this mode needs board embeddings.
    #[must_use]
    pub fn needs_vectors(self) -> bool {
        self != Self::Keyword
    }

    /// The query this mode makes of `text`. `weights` are the declared fusion
    /// weights, which only mixed reads; mixed with none declared is `None`.
    #[must_use]
    pub fn query(self, text: String, weights: Option<MixedWeights>) -> Option<BoardQuery> {
        match self {
            Self::Keyword => Some(BoardQuery::Keyword(text)),
            Self::Vector => Some(BoardQuery::Vector(text)),
            Self::Mixed => weights.map(|weights| BoardQuery::Mixed { text, weights }),
        }
    }
}

/// One board search. Every filter is optional; omitted, it keeps every card.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoardSearch {
    /// Keep cards in any of these columns. A run's card is in the column its
    /// body holds.
    pub columns: Option<BTreeSet<String>>,
    /// Keep cards in any of these states.
    pub states: Option<BTreeSet<CardState>>,
    /// Rank the kept cards against this text; `None` keeps them all, in id
    /// order.
    pub query: Option<BoardQuery>,
    /// A keyword match needs every query word somewhere on the card, its
    /// thread included; otherwise any one word matches.
    pub every_word: bool,
    /// The most cards one page returns; `None` returns every match.
    pub limit: Option<NonZeroUsize>,
    /// The `next_cursor` of the page before.
    pub after: Option<String>,
    /// The token of a queryless listing to read, at the write it pins.
    pub listing: Option<String>,
    /// Where in `listing` a range starts, so agents can split one listing.
    pub offset: Option<usize>,
    /// Totals per column and per state, with no rows.
    pub count_only: bool,
    /// Columns whose cards this search never reads: the person's own, when an
    /// agent searches (DL-574 item 3). Their cards are neither returned nor
    /// counted.
    pub withheld: BTreeSet<String>,
    /// An agent searches, not the person. A card's automatic question stores
    /// the card's words from when it was asked, which may be words the card
    /// held in the person's private column, so an agent's search never reads
    /// that stored text; the card's own current words stay searchable. Rows of
    /// withheld cards are neither matched nor counted. Card
    /// search-question-text-from-private-ask-2026-11-06.
    pub agent: bool,
}

/// Which piece of a card's text matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchField {
    /// A board card's title.
    Title,
    /// A board card's text.
    Body,
    /// A run step card's key.
    StepKey,
    /// A comment on the card.
    Comment,
    /// A question on the card.
    Question,
    /// An answer to a question on the card.
    Answer,
    /// An outcome on the card.
    Outcome,
    /// The name of a file attached to the card or its thread.
    Attachment,
}

/// How a piece matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchVia {
    /// A query word is in the text; `score` is its bm25 relevance.
    Keyword,
    /// The text is near the query in meaning; `score` is cosine similarity.
    Vector,
}

/// Why one card matched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchReason {
    /// Keyword or vector.
    pub via: MatchVia,
    /// Which piece of text.
    pub field: MatchField,
    /// The node that holds it: the card, or a node of its thread.
    pub node: NodeId,
    /// bm25 relevance for keyword, cosine similarity for vector; higher is
    /// closer.
    pub score: f64,
    /// The query words found in that piece; empty for a vector match.
    pub terms: Vec<String>,
}

/// A card made by hand on the board, or a step of a workflow run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardKind {
    /// A card tied to no run.
    Board,
    /// A run's step, whose column lives in its body.
    RunStep,
}

/// One card a search returned.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardHit {
    /// Card node id.
    pub id: NodeId,
    /// The key it was created under.
    pub key: String,
    /// Board card or run step.
    pub kind: CardKind,
    /// A board card's title.
    pub title: Option<String>,
    /// Its column; `None` for a card on no column.
    pub column: Option<String>,
    /// Every state it is in.
    pub states: Vec<CardState>,
    /// Its rank score: bm25, similarity, or fused; `None` without a query.
    pub score: Option<f64>,
    /// Why it matched, best first.
    pub reasons: Vec<MatchReason>,
    /// The latest write to the card or its thread, as a write count.
    #[serde(default)]
    pub updated_seq: i64,
}

/// What the search left out, and why, so nothing is cut silently.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSearchReport {
    /// Cards at the pinned write, archived ones included.
    pub on_board: usize,
    /// Left out by `columns`.
    pub not_in_columns: usize,
    /// Left out by `states`.
    pub not_in_states: usize,
    /// Kept by the filters, matched by no part of the query.
    pub not_matched: usize,
    /// Keyword index hits holding no query word in the card text itself,
    /// such as a word found only in stored metadata (author, ids); never
    /// returned. Only the person's read carries this count: stored metadata
    /// can hold what an agent may not see, and the person may see all of it.
    pub metadata_only_hits: usize,
    /// Pieces of text this search embedded before ranking.
    pub embedded_now: usize,
    /// Pieces of text on kept cards with no vector because the model's
    /// declared input cap refuses them; vector search cannot reach them.
    pub not_embedded: Vec<NodeId>,
    /// Visible, filter-kept text items without a current-declaration vector, including on empty pages.
    /// `None` means the declaration is unreadable, so readiness cannot be counted.
    #[serde(default)]
    pub not_yet_embedded: Option<usize>,
    /// Meaning-search availability; never includes hidden item identities or provider payloads.
    #[serde(default)]
    pub embedding_status: Option<String>,
    /// Vector hits on nodes written after the pinned write, left out.
    pub newer_than_view: usize,
    /// Pieces of text that changed while this search embedded them: each is
    /// ranked by the text this search read, and its vector is not saved, so
    /// the next search embeds the new text.
    #[serde(default)]
    pub changed_while_embedding: Vec<NodeId>,
    /// Kept cards whose nearest piece is under the model's declared
    /// similarity threshold, so meaning did not return them.
    #[serde(default)]
    pub below_threshold: usize,
    /// Node and edge rows read to see the board at the pinned write: the
    /// search's own cost, counted so a change to it can be compared. A whole
    /// board read counts every open row and edge. A compact read counts one
    /// row per card's facts, the edges that tie each keyword hit to its card,
    /// and every row and edge of the threads it read. Always zero for an
    /// agent: which read a search takes follows every keyword hit, private
    /// rows included, so any count of what it read could tell the agent that
    /// a private row holds the word.
    #[serde(default)]
    pub board_rows_read: usize,
    /// Keyword index hits read, across every page drained.
    #[serde(default)]
    pub keyword_hits_read: usize,
    /// Node payloads decoded at the pinned write: the search's own cost,
    /// beside `board_rows_read`.
    #[serde(default)]
    pub board_nodes_decoded: usize,
    /// Cards in a private column now, or once a decision lands, that were not
    /// at the listing's pin: on this page, or in all of a `count_only` listing.
    /// Each keeps its position.
    #[serde(default)]
    pub withheld: usize,
    /// Cards this listing holds, and this reader sees, with a settings decision
    /// `work.db` does not hold yet, which a paged read does not lay over its rows.
    /// A card outside the filters or gone private is not counted here.
    #[serde(default)]
    pub decisions_ahead: usize,
    /// Commit completed after admission within the budget. The committed
    /// result remains authoritative; this is the overrun in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication_overrun_ms: Option<u128>,
}

/// Totals after the filters and any query, before paging.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSearchCounts {
    /// Cards per column; a card on no column is under the empty name.
    pub columns: BTreeMap<String, usize>,
    /// Cards per state. A card is in every state that holds for it, so these
    /// overlap and need not add up to `matched`.
    pub states: BTreeMap<CardState, usize>,
}

/// A queryless listing, which others can read by range while the board changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardListing {
    /// Names this listing: its write, its filters and the private columns it
    /// was made under.
    pub token: String,
    /// The positions a range can read, withheld cards included.
    pub positions: usize,
}

/// One page of a board search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardSearchPage {
    /// The write the board was read at.
    pub at: Snapshot,
    /// This page's cards, best first.
    pub cards: Vec<CardHit>,
    /// Every card that matched, across all pages.
    pub matched: usize,
    /// `true` when more matches follow this page.
    pub truncated: bool,
    /// Pass as `after` for the next page.
    pub next_cursor: Option<String>,
    /// What was left out and why.
    pub report: BoardSearchReport,
    /// The listing this page belongs to; `None` for a ranked query, and for
    /// a page showing a decision `work.db` does not hold yet, whose rows no
    /// listing could read again.
    pub listing: Option<BoardListing>,
    /// Totals, for a `count_only` search alone.
    pub counts: Option<BoardSearchCounts>,
}

/// One absolute budget shared by setup, ranking and publication admission.
///
/// The timer can cut only an await, so every CPU loop of the search also asks
/// [`within`] as it goes; without that a board-wide pass runs to its end past
/// the budget.
///
/// Card 4ffff96f (G2: search deadline lives in hylla-work, so one budget
/// cannot cover both paths): this budget is this crate's own type and
/// `hylla_search::hybrid` takes none, so corpus search has no budget.
#[derive(Clone, Copy)]
pub(crate) struct SearchDeadline {
    start: std::time::Instant,
    end: std::time::Instant,
    budget_ms: u64,
}

impl SearchDeadline {
    pub(crate) fn new(start: std::time::Instant, budget_ms: u64) -> Result<Self, WorkError> {
        let end = start
            .checked_add(std::time::Duration::from_millis(budget_ms))
            .ok_or(WorkError::SearchDeadlineOutOfRange { budget_ms })?;
        Ok(Self {
            start,
            end,
            budget_ms,
        })
    }

    pub(crate) fn expired(self) -> bool {
        std::time::Instant::now() >= self.end
    }

    pub(crate) fn error(self) -> WorkError {
        WorkError::SearchDeadlineExceeded {
            budget_ms: self.budget_ms,
            elapsed_ms: Box::new(self.start.elapsed().as_millis()),
        }
    }

    pub(crate) async fn run<T, E: From<WorkError>>(
        self,
        future: impl std::future::Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        if self.expired() {
            return Err(self.error().into());
        }
        let result = tokio::time::timeout_at(tokio::time::Instant::from_std(self.end), future)
            .await
            .map_err(|_| E::from(self.error()))?;
        // A CPU-bound poll may finish without yielding to the timer.
        if self.expired() {
            return Err(self.error().into());
        }
        result
    }
}

/// Fails once `deadline` has passed. Called inside every CPU loop, because the
/// timer around the search can only cut it at an await.
fn within(deadline: Option<SearchDeadline>) -> Result<(), WorkError> {
    match deadline {
        Some(deadline) if deadline.expired() => Err(deadline.error()),
        _ => Ok(()),
    }
}

const CURSOR_PREFIX: &str = "board-search";
const LISTING_PREFIX: &str = "board-listing";

/// The kinds of row that hold card text: the only rows a keyword hit can be a
/// piece of. The index also holds receipts and every other work row, and its
/// text includes each row's stored JSON, so a word such as a payload key
/// matches them all; filtered in the index, they never reach the drain or its
/// counts.
const CARD_TEXT_KINDS: [WorkNodeKind; 6] = [
    WorkNodeKind::Card,
    WorkNodeKind::Comment,
    WorkNodeKind::Question,
    WorkNodeKind::Answer,
    WorkNodeKind::Outcome,
    WorkNodeKind::Attachment,
];

/// Rows the keyword drain asks for in one statement: one more than every row
/// open at the pin, which no match can exceed, so the whole match is read by
/// one statement. Each further page would re-run the whole match. A board too
/// large for the bound still drains, page by page, never cut.
fn keyword_drain_rows(open_rows: usize) -> NonZeroU32 {
    let rows = u32::try_from(open_rows.saturating_add(1)).unwrap_or(u32::MAX);
    NonZeroU32::new(rows).unwrap_or(NonZeroU32::MIN)
}

/// One page of the keyword drain, at the pinned write, over card text alone.
fn keyword_drain_query(
    sent: &str,
    scope: &Scope,
    at: Snapshot,
    page_rows: NonZeroU32,
    after: Option<Cursor>,
) -> SearchQuery {
    SearchQuery {
        query: sent.to_owned(),
        kinds: CARD_TEXT_KINDS.iter().map(|k| k.as_str().into()).collect(),
        scope: Some(scope.clone()),
        snapshot: Some(SnapshotPredicate::At(at)),
        after,
        page_rows: Some(page_rows),
        ..SearchQuery::default()
    }
}

/// The edges a piece of card text hangs on its card by: a thread entry's
/// `on`, an answer's `answers` to its question, a file's `attached_to`.
const THREAD_EDGES: [WorkEdgeKind; 3] = [
    WorkEdgeKind::On,
    WorkEdgeKind::Answers,
    WorkEdgeKind::AttachedTo,
];

fn is_thread_edge(edge: &Edge) -> bool {
    THREAD_EDGES
        .iter()
        .any(|kind| edge.relation_kind.as_deref() == Some(kind.as_str()))
}

/// The edges a compact search read from its keyword hits toward their cards,
/// kept by the row they leave, so what any subset of the hits reaches, and
/// what reaching it costs, is known without reading again. A reader's cost is
/// then counted from the hits it may see alone.
#[derive(Default)]
struct HitWalk {
    out: HashMap<NodeId, Vec<Edge>>,
}

impl HitWalk {
    /// Every card `hits` hang on by up to [`THREAD_HOPS`] thread edges, in id
    /// order, and the edge rows a walk from these hits alone reads: the read
    /// walk replayed, which holds every edge this one needs, since no row is
    /// nearer these hits than it was to all of them. It may name a card whose
    /// thread does not hold the hit as a piece; reading that card's thread
    /// decides, as the whole board read does. It never misses one that does,
    /// since every way a piece hangs on its card is one of these edges.
    fn reach<'a>(
        &'a self,
        hits: impl IntoIterator<Item = &'a NodeId>,
    ) -> (BTreeSet<NodeId>, usize) {
        let mut cards = BTreeSet::new();
        let mut seen: HashSet<&NodeId> = HashSet::new();
        let mut frontier: Vec<&NodeId> = Vec::new();
        let mut reach = |id: &'a NodeId, frontier: &mut Vec<&'a NodeId>| {
            if !seen.insert(id) {
                return;
            }
            if WorkNodeKind::of_id(id) == Some(WorkNodeKind::Card) {
                cards.insert(id.clone());
            } else {
                frontier.push(id);
            }
        };
        for id in hits {
            reach(id, &mut frontier);
        }
        let mut read = 0;
        for _ in 0..THREAD_HOPS {
            if frontier.is_empty() {
                break;
            }
            let mut next = Vec::new();
            for from in frontier {
                let out = self.out.get(from).map_or(&[][..], Vec::as_slice);
                read += out.len();
                for edge in out.iter().filter(|edge| is_thread_edge(edge)) {
                    reach(&edge.to, &mut next);
                }
            }
            frontier = next;
        }
        (cards, read)
    }

    /// Whether `hit` is a question its own card raised about itself: one
    /// cause, the card it is on. It stores the card's words from when it was
    /// asked, which an agent never reads ([`Board::read`]). Known only when
    /// the walk read cause edges.
    fn automatic(&self, hit: &NodeId) -> bool {
        if WorkNodeKind::of_id(hit) != Some(WorkNodeKind::Question) {
            return false;
        }
        let out = self.out.get(hit).map_or(&[][..], Vec::as_slice);
        let mut causes = out
            .iter()
            .filter(|edge| edge.relation_kind.as_deref() == Some(WorkEdgeKind::CausedBy.as_str()));
        match (causes.next(), causes.next()) {
            (Some(cause), None) => out.iter().any(|edge| {
                edge.relation_kind.as_deref() == Some(WorkEdgeKind::On.as_str())
                    && edge.to == cause.to
            }),
            _ => false,
        }
    }
}

/// The longest way from a piece to its card: a file on an answer, the
/// answer's question, the question's card.
const THREAD_HOPS: usize = 3;

/// Up to this many cards' threads the compact read is always kept, so adding
/// cards a search does not return never changes what it costs. 64 is a
/// judged bound, not a measured crossover: it sits well under one storage
/// statement's batch of ids (about 250 a statement on the big fixture's head
/// read), so the facts and 64 threads stay a handful of statements on a
/// board of ordinary threads.
const COMPACT_ALWAYS_UP_TO: usize = 64;

/// Whether to read the whole board of `cards` cards rather than `threads`
/// cards' threads. What either read costs follows the rows and edges it
/// maps, not the cards: the compact read maps the facts, the walk from the
/// hits, and then each thread row and edge once
/// ([`WorkGraph::cards_search_head_at`]); the whole read maps every row and
/// edge once. The cards' facts give the card count and not each thread's
/// size, so the share of cards stands in for the share of rows: past half
/// the cards, on threads of like size, the compact read maps most of the
/// board's thread rows on top of the facts and the walk, and the whole read
/// is taken. On a board whose rows sit on a few cards the stand-in misjudges
/// both ways; card wave2-w1-f3-rare-edges-2026-11-06.
fn whole_read_is_cheaper(threads: usize, cards: usize) -> bool {
    threads > COMPACT_ALWAYS_UP_TO && threads.saturating_mul(2) > cards
}

/// Past this many keyword hits the compact read hands the search to the whole
/// read before it reads the cards' facts. The card count that
/// [`whole_read_is_cheaper`] weighs the hits against comes only from those
/// facts, and the whole read reuses neither them nor the decisions read
/// beside them, so a search with this many hits on an ordinary board would
/// pay for both and then the whole read. At this many hits the whole read is
/// taken anyway on any board of under twice as many cards. On a larger
/// board, with few of its cards hit, the compact read would have been
/// cheaper; this one then costs what the whole read alone costs, never more.
/// Card wave2-w1-f3-rare-edges-2026-11-06.
const WHOLE_READ_FROM_HITS: usize = 16 * COMPACT_ALWAYS_UP_TO;

/// What a search asks when it can be answered without the whole board: `None`
/// when it cannot, `Some(None)` with no query, `Some(Some(text))` for whole
/// keywords. A last word still being typed stands for every word on the board
/// it begins, and Waiting holds for a card by every question on it, so both
/// need the whole board; with neither, every card's compact facts decide every
/// filter and count. With no query, only a page of at most
/// [`COMPACT_ALWAYS_UP_TO`] cards. A larger page, or none, can need more
/// threads than that, and only the facts would tell; reading them to then
/// take the whole read anyway is the dearest outcome, and on a board too
/// small for the threads to cost more, the whole read is small too.
fn compact_query(req: &BoardSearch) -> Option<Option<&str>> {
    if req
        .states
        .as_ref()
        .is_some_and(|keep| keep.contains(&CardState::Waiting))
    {
        return None;
    }
    match &req.query {
        None => req
            .limit
            .is_some_and(|limit| limit.get() <= COMPACT_ALWAYS_UP_TO)
            .then_some(None),
        Some(BoardQuery::Keyword(text)) if Asked::of(text).prefix.is_none() => {
            Some(Some(text.as_str()))
        }
        Some(_) => None,
    }
}

/// What the compact read had read when it hands a search to the whole board
/// read, so that read neither drains the keyword index nor reads the
/// decisions ahead a second time. Both were read at `at`, so the whole read
/// is read at `at` too.
struct Handed {
    at: Snapshot,
    /// `None` when the search was handed on before the decisions were read
    /// ([`WHOLE_READ_FROM_HITS`]); the whole read then reads them itself.
    ahead: Option<DecisionsAhead>,
    /// The keyword drain, for a keyword search. For an agent it may lack the
    /// own rows of withheld cards, which the whole read hides from it anyway.
    hits: Option<Vec<SearchHit>>,
}

/// What [`WorkGraph::stage_compact`] ends with.
enum Compact {
    Page(Box<BoardSearchPage>),
    Whole(Handed),
}

/// `page` as `req`'s reader gets it.
///
/// An agent's `board_rows_read` is zero. Which read a search takes, and how
/// much of it, is chosen from the keyword hits before the edges that show
/// which of them are hidden from an agent are read: walking those edges
/// first costs most of a search with many hits. So the rows read follow the
/// private text too. Reporting the whole read's figure on both reads would
/// need the board's row and edge count, which no read gives without mapping
/// every row; zero depends on nothing.
///
/// An agent's `metadata_only_hits` is zero too. Stored metadata can hold a
/// name an agent may not see, so a count of hits found only there could tell
/// the agent that hidden text holds the word. Only the person's read carries
/// it. Every other count is the same on both reads.
fn for_reader(req: &BoardSearch, mut page: BoardSearchPage) -> BoardSearchPage {
    if req.agent {
        page.report.board_rows_read = 0;
        page.report.metadata_only_hits = 0;
    }
    page
}

/// The words sent to the index, joined by spaces alone, so no mark in the
/// text is read as a qualified name and narrowed away before the index sees
/// it.
fn sent_words(sought: &BTreeSet<String>) -> String {
    sought
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Where the page that starts at `offset` ends, out of `matched`.
fn page_end(limit: Option<NonZeroUsize>, offset: usize, matched: usize) -> usize {
    limit.map_or(matched, |l| offset.saturating_add(l.get()).min(matched))
}

/// One page of `matched` cards, `cards` its cards, ending at `end`. A ranked
/// page belongs to no listing and carries no totals.
fn page_of(
    at: Snapshot,
    cards: Vec<CardHit>,
    matched: usize,
    end: usize,
    binding: &Binding,
    report: BoardSearchReport,
) -> BoardSearchPage {
    let truncated = end < matched;
    BoardSearchPage {
        at,
        cards,
        matched,
        truncated,
        next_cursor: truncated.then(|| cursor(at, end, binding)),
        report,
        listing: None,
        counts: None,
    }
}

/// What a cursor or listing token must match to be read: the request it came
/// from and the private columns it was made under, held apart so a change to
/// those columns can be refused as what it is. Digests, so a token carries no
/// query text and no path.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Binding {
    request: String,
    private: String,
}

fn digest(parts: &[&str]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part.len().to_be_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize()
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Binding {
    fn of(req: &BoardSearch, artifact: &ArtifactRef, path: Option<&camino::Utf8Path>) -> Self {
        let mode = req.query.as_ref().map(|query| match query {
            BoardQuery::Keyword(_) => SearchMode::Keyword,
            BoardQuery::Vector(_) => SearchMode::Vector,
            BoardQuery::Mixed { .. } => SearchMode::Mixed,
        });
        Self {
            request: digest(&[
                &artifact.to_string(),
                path.map_or("", camino::Utf8Path::as_str),
                &format!("{:?}", req.columns),
                &format!("{:?}", req.states),
                mode.map_or("", SearchMode::as_str),
                req.query.as_ref().map_or("", BoardQuery::text),
                if req.every_word { "every" } else { "any" },
            ]),
            private: digest(&[&format!("{:?}", req.withheld)]),
        }
    }
}

fn cursor(at: Snapshot, offset: usize, binding: &Binding) -> String {
    format!(
        "{CURSOR_PREFIX}:{}:{offset}:{}:{}",
        at.value(),
        binding.request,
        binding.private
    )
}

fn listing_token(at: Snapshot, binding: &Binding) -> String {
    format!(
        "{LISTING_PREFIX}:{}:{}:{}",
        at.value(),
        binding.request,
        binding.private
    )
}

/// A write a cursor or listing token pins, and where in it to read.
#[derive(Debug, PartialEq, Eq)]
struct Pin {
    at: Snapshot,
    offset: usize,
    binding: Binding,
}

fn pinned_at(raw: &str, at: &str) -> Result<Snapshot, WorkError> {
    let bad = || WorkError::BadSearchCursor {
        cursor: raw.to_owned(),
    };
    let at: i64 = at.parse().map_err(|_| bad())?;
    if at < 0 || at % Snapshot::SCALE != 0 {
        return Err(bad());
    }
    Ok(Snapshot::new(at))
}

fn parse_cursor(raw: &str) -> Result<Pin, WorkError> {
    let parts: Vec<&str> = raw.split(':').collect();
    let [CURSOR_PREFIX, at, offset, request, private] = parts[..] else {
        return Err(WorkError::BadSearchCursor {
            cursor: raw.to_owned(),
        });
    };
    Ok(Pin {
        at: pinned_at(raw, at)?,
        offset: offset.parse().map_err(|_| WorkError::BadSearchCursor {
            cursor: raw.to_owned(),
        })?,
        binding: Binding {
            request: request.to_owned(),
            private: private.to_owned(),
        },
    })
}

fn parse_listing(raw: &str, offset: Option<usize>) -> Result<Pin, WorkError> {
    let parts: Vec<&str> = raw.split(':').collect();
    let [LISTING_PREFIX, at, request, private] = parts[..] else {
        return Err(WorkError::BadSearchCursor {
            cursor: raw.to_owned(),
        });
    };
    Ok(Pin {
        at: pinned_at(raw, at)?,
        offset: offset.unwrap_or(0),
        binding: Binding {
            request: request.to_owned(),
            private: private.to_owned(),
        },
    })
}

/// Refuses paging parts that cannot mean anything together.
fn check_paging(req: &BoardSearch) -> Result<(), WorkError> {
    let refuse = |reason| Err(WorkError::BoardListingRequest { reason });
    if req.offset.is_some() && req.listing.is_none() {
        return refuse("offset reads a range of a listing, so it needs listing");
    }
    if req.listing.is_some() && req.query.is_some() {
        return refuse("a listing holds no query; a ranked search pages by cursor");
    }
    if req.listing.is_some() && req.after.is_some() {
        return refuse("give listing or cursor, not both");
    }
    if req.count_only && (req.limit.is_some() || req.offset.is_some() || req.after.is_some()) {
        return refuse("count_only returns no rows, so it takes no limit, offset or cursor");
    }
    Ok(())
}

/// Fails on a hit from outside `artifact`: every leg reads this board's scope
/// alone, so such a hit means a store ignored the scope, and it is never
/// passed on.
fn refuse_foreign(artifact: &ArtifactRef, id: &NodeId) -> Result<(), WorkError> {
    let own = format!("{artifact}/");
    if id.as_str().starts_with(&own) {
        Ok(())
    } else {
        Err(WorkError::SearchOutOfScope { id: id.clone() })
    }
}

/// One vector hit as the ranking reads it.
struct Found {
    id: NodeId,
    score: f32,
}

/// One vector scan's hits, refused when any is foreign or when they fill all
/// `k` slots. Scope is checked first: a scan that ignored the scope also
/// overfills, and the leak is the fault to name.
fn checked_scan(
    artifact: &ArtifactRef,
    hits: Vec<SearchHit>,
    k: NonZeroU32,
    rows: usize,
) -> Result<Vec<SearchHit>, WorkError> {
    for hit in &hits {
        refuse_foreign(artifact, &hit.id)?;
    }
    if hits.len() >= k.get() as usize {
        return Err(WorkError::BoardTooLargeForVectorScan { rows });
    }
    Ok(hits)
}

/// The words of `text` as the match check compares them: maximal runs of
/// letters and digits, lowercased, accents folded as the full-text index
/// folds them.
fn words(text: &str) -> BTreeSet<String> {
    // Repeated body words need normalization only once, not once per occurrence.
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|word| word.to_lowercase().chars().map(unaccent).collect())
        .collect()
}

/// [`words`] in the order they are written, repeats kept.
fn word_list(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase().chars().map(unaccent).collect())
        .collect()
}

/// What a keyword query asks of the text. A person searches as they type, so
/// the last word, while nothing follows it, may be only the start of the word
/// they mean: it matches any word that begins with it. Every other word, and a
/// last word followed by a space or a mark, matches whole.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    whole: BTreeSet<String>,
    prefix: Option<String>,
}

impl Asked {
    fn of(text: &str) -> Self {
        let mut list = word_list(text);
        let typing = text.chars().last().is_some_and(char::is_alphanumeric);
        let prefix = if typing { list.pop() } else { None };
        Self {
            whole: list.into_iter().collect(),
            prefix,
        }
    }

    /// The whole words the index is asked for: every whole word, the last
    /// word itself, and every word of `board` the last word begins. The index
    /// matches whole words only, so the board's own words are what a
    /// beginning can stand for; the last word goes too, so a hit on it in
    /// stored metadata alone is still counted.
    fn sought(
        &self,
        board: &Board,
        deadline: Option<SearchDeadline>,
    ) -> Result<BTreeSet<String>, WorkError> {
        let mut sought = self.whole.clone();
        if let Some(prefix) = &self.prefix {
            sought.insert(prefix.clone());
            for piece in board.pieces.values() {
                within(deadline)?;
                for (_, text) in &piece.fields {
                    sought.extend(
                        words(text)
                            .into_iter()
                            .filter(|w| w.starts_with(prefix.as_str())),
                    );
                }
            }
        }
        Ok(sought)
    }

    /// Whether `held`, the words found on one card, answer every part asked.
    fn all_held(&self, held: &BTreeSet<&str>) -> bool {
        self.whole.iter().all(|w| held.contains(w.as_str()))
            && self
                .prefix
                .as_ref()
                .is_none_or(|p| held.iter().any(|w| w.starts_with(p.as_str())))
    }
}

/// A lowercase Latin letter without its accent. The index removes accents,
/// so a check that kept them would turn away hits the index rightly found;
/// folding more letters than the index does only ever keeps a hit.
fn unaccent(c: char) -> char {
    match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' | 'ŧ' => 't',
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

/// One card as the search sees it.
struct Card {
    id: NodeId,
    key: String,
    kind: CardKind,
    title: Option<String>,
    column: Option<String>,
    states: Vec<CardState>,
    updated_seq: i64,
    kept: bool,
}

/// A node holding text of one card.
struct Piece {
    card: usize,
    /// The texts a keyword match checks, by field.
    fields: Vec<(MatchField, String)>,
    /// The text a vector embeds; `None` for a piece that is not embedded.
    embed: Option<String>,
    /// The field a vector match reports.
    vector_field: MatchField,
    /// The index holds names this piece's words never say, so this piece's
    /// own score may not come from its index row.
    hides_names: bool,
}

#[derive(Default)]
struct Board {
    cards: Vec<Card>,
    pieces: HashMap<NodeId, Piece>,
    /// Rows this reader may not see: never matched, ranked, embedded or
    /// counted. Empty for the person.
    hidden: HashSet<NodeId>,
}

fn joined(title: Option<&str>, body: &str) -> String {
    match title {
        Some(title) => format!("{title}\n\n{body}"),
        None => body.to_owned(),
    }
}

impl Board {
    /// `cards`, given in id order, as `head` holds them, with every decision
    /// in `ahead` laid over them, as every board read shows them: a decided
    /// request no longer waits, and its card is in the column the answer's
    /// write will put it in. `head` holds each card's thread: the whole
    /// board, or these cards' threads as a search reads them
    /// ([`WorkGraph::cards_search_head_at`]). What this reads of a thread is
    /// what that read holds; a new read here needs it there too.
    fn read(
        head: &WorkHead,
        cards: &[NodeId],
        req: &BoardSearch,
        ahead: &DecisionsAhead,
        report: &mut BoardSearchReport,
        deadline: Option<SearchDeadline>,
    ) -> Result<Self, WorkError> {
        let mut board = Self::default();
        for id in cards.iter().cloned() {
            within(deadline)?;
            let node = head.node(&id)?;
            let step = head
                .edges_from(&id)?
                .iter()
                .any(|e| e.kind == WorkEdgeKind::StepOf);
            let (kind, column) = match (&node.column, step) {
                (Some(column), _) => (
                    CardKind::Board,
                    ahead.column_of(&id, Some(column)).map(str::to_owned),
                ),
                (None, true) => (CardKind::RunStep, Some(node.body.clone())),
                (None, false) => (CardKind::RunStep, None),
            };
            if column.as_ref().is_some_and(|c| req.withheld.contains(c)) {
                if req.agent {
                    board.hide_thread(head, &id, deadline)?;
                }
                continue;
            }
            let idx = board.cards.len();
            let key = head.key(&id)?.to_owned();
            // A listing matches no text, so its cost stays with its cards,
            // whatever threads hang under them.
            let waiting = if req.query.is_none() {
                waiting_without_text(head, &id, ahead)?
            } else {
                let own = match kind {
                    CardKind::Board => Piece {
                        card: idx,
                        fields: vec![
                            (MatchField::Title, node.title.clone().unwrap_or_default()),
                            (MatchField::Body, node.body.clone()),
                        ],
                        embed: Some(joined(node.title.as_deref(), &node.body)),
                        vector_field: MatchField::Body,
                        hides_names: false,
                    },
                    CardKind::RunStep => Piece {
                        card: idx,
                        fields: vec![(MatchField::StepKey, key.clone())],
                        embed: None,
                        vector_field: MatchField::StepKey,
                        hides_names: false,
                    },
                };
                let mut waiting = false;
                let mut thread = vec![(id.clone(), own)];
                let mut holders = vec![id.clone()];
                for from in head.sources_into(&id, WorkEdgeKind::On) {
                    // One card's thread can hold most of the board.
                    within(deadline)?;
                    let on = head.node(&from)?;
                    let field = match on.kind {
                        WorkNodeKind::Comment => MatchField::Comment,
                        WorkNodeKind::Outcome => MatchField::Outcome,
                        WorkNodeKind::Question => MatchField::Question,
                        other => {
                            return Err(WorkError::Corrupt {
                                id: on.id,
                                reason: format!("{other:?} node is `on` a card"),
                            });
                        }
                    };
                    if on.kind == WorkNodeKind::Question {
                        let answers = head.sources_into(&from, WorkEdgeKind::Answers);
                        waiting |= answers.is_empty() && ahead.on_question(&from).is_none();
                        for answer in answers {
                            let node = head.node(&answer)?;
                            holders.push(answer.clone());
                            thread.push((answer, text_piece(idx, MatchField::Answer, &node)));
                        }
                        // Card search-question-text-from-private-ask-2026-11-06:
                        // the stored words may be from the card's private era,
                        // and the card's current words are its own piece already.
                        if req.agent && head.is_automatic_question(&from, &id)? {
                            holders.push(from.clone());
                            board.hidden.insert(from);
                            continue;
                        }
                    }
                    holders.push(from.clone());
                    thread.push((from, text_piece(idx, field, &on)));
                }
                for holder in holders {
                    within(deadline)?;
                    for file in head.attachments_of(&holder)? {
                        thread.push((
                            file.id.clone(),
                            Piece {
                                card: idx,
                                fields: vec![(MatchField::Attachment, file.body.clone())],
                                embed: None,
                                vector_field: MatchField::Attachment,
                                hides_names: false,
                            },
                        ));
                    }
                }
                board.pieces.extend(thread);
                waiting
            };

            let states = card_states(node.archived, waiting);
            let kept = if left_by_columns(req, column.as_ref()) {
                report.not_in_columns += 1;
                false
            } else if req
                .states
                .as_ref()
                .is_some_and(|keep| !states.iter().any(|s| keep.contains(s)))
            {
                report.not_in_states += 1;
                false
            } else {
                true
            };
            let updated_seq = head.thread_latest(&id)?.value() / Snapshot::SCALE;
            board.cards.push(Card {
                id,
                key,
                kind,
                title: node.title,
                column,
                states,
                updated_seq,
                kept,
            });
        }
        report.on_board = board.cards.len();
        Ok(board)
    }

    /// Hides a withheld card and every row of its thread, so an agent's
    /// search neither matches nor counts what is not theirs to see. Card
    /// search-question-text-from-private-ask-2026-11-06.
    fn hide_thread(
        &mut self,
        head: &WorkHead,
        card: &NodeId,
        deadline: Option<SearchDeadline>,
    ) -> Result<(), WorkError> {
        let mut holders = vec![card.clone()];
        for from in head.sources_into(card, WorkEdgeKind::On) {
            within(deadline)?;
            if WorkNodeKind::of_id(&from) == Some(WorkNodeKind::Question) {
                holders.extend(head.sources_into(&from, WorkEdgeKind::Answers));
            }
            holders.push(from);
        }
        for holder in holders {
            for file in head.attachments_of(&holder)? {
                self.hidden.insert(file.id);
            }
            self.hidden.insert(holder);
        }
        Ok(())
    }
}

/// Whether `req`'s `columns` filter leaves out a card in `column`.
fn left_by_columns(req: &BoardSearch, column: Option<&String>) -> bool {
    req.columns
        .as_ref()
        .is_some_and(|keep| !column.is_some_and(|c| keep.contains(c)))
}

/// The column a card's place holds it in: its own, or a run's card's.
fn listed_column(place: &WorkCardPlace) -> Option<&String> {
    place.column.as_ref().or(place.step_column.as_ref())
}

/// Every state a card is in, in order.
fn card_states(archived: bool, waiting: bool) -> Vec<CardState> {
    let mut states = vec![if archived {
        CardState::Archived
    } else {
        CardState::Active
    }];
    if waiting {
        states.push(CardState::Waiting);
    }
    states.sort();
    states
}

/// Totals per column and per state. A card on no column is under the empty name.
fn count_rows<'a>(
    rows: impl Iterator<Item = (Option<&'a String>, &'a Vec<CardState>)>,
) -> BoardSearchCounts {
    let mut counts = BoardSearchCounts::default();
    for (column, states) in rows {
        *counts
            .columns
            .entry(column.cloned().unwrap_or_default())
            .or_default() += 1;
        for state in states {
            *counts.states.entry(*state).or_default() += 1;
        }
    }
    counts
}

/// Whether card `id` carries a question nobody has answered, read from row
/// kinds and edges alone.
fn waiting_without_text(
    head: &WorkHead,
    id: &NodeId,
    ahead: &DecisionsAhead,
) -> Result<bool, WorkError> {
    let mut waiting = false;
    for from in head.sources_into(id, WorkEdgeKind::On) {
        let kind = head.row_of(&from)?.core.kind.as_str();
        if kind == WorkNodeKind::Question.as_str() {
            waiting |= head.sources_into(&from, WorkEdgeKind::Answers).is_empty()
                && ahead.on_question(&from).is_none();
        } else if kind != WorkNodeKind::Comment.as_str() && kind != WorkNodeKind::Outcome.as_str() {
            return Err(WorkError::Corrupt {
                id: from,
                reason: format!("{kind} node is `on` a card"),
            });
        }
    }
    Ok(waiting)
}

fn text_piece(card: usize, field: MatchField, node: &WorkNode) -> Piece {
    Piece {
        card,
        fields: vec![(field, joined(node.title.as_deref(), &node.body))],
        embed: Some(joined(node.title.as_deref(), &node.body)),
        vector_field: field,
        hides_names: (node.body == crate::PRIVATE_RECIPIENTS_WORDS
            && matches!(node.change, Some(crate::BoardChange::Recipients { .. })))
            || !node.private_place_fields().is_empty(),
    }
}

/// Matches per card, best score and every reason.
#[derive(Default)]
struct Ranked {
    by_card: BTreeMap<usize, (f64, Vec<MatchReason>)>,
}

impl Ranked {
    fn add(&mut self, card: usize, reason: MatchReason) {
        let entry = self
            .by_card
            .entry(card)
            .or_insert((f64::NEG_INFINITY, Vec::new()));
        entry.0 = entry.0.max(reason.score);
        entry.1.push(reason);
    }

    /// Cards best first, the id breaking a tie.
    fn order(
        &self,
        board: &Board,
        deadline: Option<SearchDeadline>,
    ) -> Result<Vec<usize>, WorkError> {
        within(deadline)?;
        let mut cards: Vec<usize> = self.by_card.keys().copied().collect();
        cards.sort_by(|a, b| {
            self.by_card[b]
                .0
                .total_cmp(&self.by_card[a].0)
                .then_with(|| board.cards[*a].id.as_str().cmp(board.cards[*b].id.as_str()))
        });
        Ok(cards)
    }
}

impl WorkGraph {
    /// Runs one board search: filters, then the query if any, then one page.
    ///
    /// `vectors` serves vector and mixed queries; keyword reads need no provider.
    /// Missing item vectors remain keyword-searchable while durable work prepares them.
    ///
    /// # Errors
    /// [`WorkError::VectorSearchUnavailable`] for a vector or mixed query with
    /// no `vectors`; [`WorkError::EmptyQuery`] for a query with no word;
    /// [`WorkError::BadSearchCursor`] or [`WorkError::SearchCursorStale`] for
    /// an `after` that is not, or no longer, this board's;
    /// [`WorkError::QueryTooLong`] for a query over the model's input cap;
    /// [`WorkError::Embedding`] when the model fails; storage failure.
    pub async fn search_board(
        &self,
        req: &BoardSearch,
        vectors: Option<&BoardVectors>,
    ) -> Result<BoardSearchPage, WorkError> {
        self.search_board_deciding(req, vectors, None).await
    }

    /// [`search_board`](Self::search_board) with every decision `settings`
    /// holds laid over the board first ([`DecisionsAhead`]), so a decided
    /// request's card is filtered and returned in the column and state every
    /// board read shows it in. `None` searches `work.db` alone.
    ///
    /// # Errors
    /// As [`search_board`](Self::search_board); a `settings.db` read failure.
    pub async fn search_board_deciding(
        &self,
        req: &BoardSearch,
        vectors: Option<&BoardVectors>,
        settings: Option<&SettingsDb>,
    ) -> Result<BoardSearchPage, WorkError> {
        self.search_board_before(req, vectors, settings, None).await
    }

    pub(crate) async fn search_board_before(
        &self,
        req: &BoardSearch,
        vectors: Option<&BoardVectors>,
        settings: Option<&SettingsDb>,
        deadline: Option<SearchDeadline>,
    ) -> Result<BoardSearchPage, WorkError> {
        let staged = self.stage_search_board(req, vectors, settings, deadline);
        match deadline {
            Some(deadline) => deadline.run(staged).await,
            None => staged.await,
        }
    }

    async fn stage_search_board(
        &self,
        req: &BoardSearch,
        vectors: Option<&BoardVectors>,
        settings: Option<&SettingsDb>,
        deadline: Option<SearchDeadline>,
    ) -> Result<BoardSearchPage, WorkError> {
        check_paging(req)?;
        let binding = Binding::of(req, &self.artifact, self.path.as_deref());
        let (given, pin) = match (&req.after, &req.listing) {
            (Some(raw), _) => (Some(raw), Some(parse_cursor(raw)?)),
            (None, Some(raw)) => (Some(raw), Some(parse_listing(raw, req.offset)?)),
            (None, None) => (None, None),
        };
        if let (Some(raw), Some(pin)) = (given, &pin) {
            if pin.binding.request != binding.request {
                return Err(WorkError::BadSearchCursor {
                    cursor: raw.clone(),
                });
            }
            if pin.binding.private != binding.private {
                return Err(WorkError::ListingPrivacyChanged);
            }
        }
        if let Some(query) = &req.query {
            if words(query.text()).is_empty() {
                return Err(WorkError::EmptyQuery);
            }
            if query.needs_vectors() && vectors.is_none() {
                return Err(WorkError::VectorSearchUnavailable);
            }
        }
        let high = self.high_water().await?;
        if let (Some(raw), Some(pin)) = (given, &pin) {
            if req.query.is_some() && pin.at != high {
                return Err(WorkError::SearchCursorStale {
                    cursor_at: pin.at.value(),
                    board_at: high.value(),
                });
            }
            if pin.at > high {
                return Err(WorkError::BadSearchCursor {
                    cursor: raw.clone(),
                });
            }
        }
        let offset = pin.as_ref().map_or(0, |pin| pin.offset);
        let at = pin.as_ref().map_or(high, |pin| pin.at);
        if req.query.is_none() && (req.limit.is_some() || pin.is_some()) {
            let page = self
                .listing_range(req, settings, &binding, at, offset, high)
                .await?;
            return Ok(for_reader(req, page));
        }
        // Past a listing, `at` is the newest write, so the compact read and
        // any whole read it hands on to pin the same write.
        let mut handed = None;
        if let Some(text) = compact_query(req) {
            match self
                .stage_compact(req, text, settings, at, offset, &binding, deadline)
                .await?
            {
                Compact::Page(page) => return Ok(for_reader(req, *page)),
                Compact::Whole(read) => handed = Some(read),
            }
        }
        let head = match &handed {
            Some(read) => self.head_at(read.at).await?,
            None => self.head_at(at).await?,
        };
        // The head build has no clock check inside; a deadline it ran past stops the search here.
        within(deadline)?;
        let mut report = BoardSearchReport {
            board_rows_read: head.row_count() + head.edge_count(),
            ..BoardSearchReport::default()
        };
        let (ahead, handed_hits) = match handed {
            Some(Handed {
                ahead: Some(ahead),
                hits,
                ..
            }) => (ahead, hits),
            unread => (
                match settings {
                    Some(settings) => DecisionsAhead::read(self, &head, settings).await?,
                    None => DecisionsAhead::default(),
                },
                unread.and_then(|read| read.hits),
            ),
        };
        let board = Board::read(
            &head,
            &head.ids_of(WorkNodeKind::Card),
            req,
            &ahead,
            &mut report,
            deadline,
        )?;
        match self.current_board_embedding_nodes().await {
            Ok(current) => {
                let pending = board
                    .pieces
                    .iter()
                    .filter(|(id, piece)| {
                        piece.embed.is_some()
                            && board.cards[piece.card].kept
                            && !current.contains(*id)
                    })
                    .count();
                report.not_yet_embedded = Some(pending);
                if pending > 0 {
                    report.embedding_status = Some(if self.write_embeddings.as_ref().is_some_and(|runtime|
                        runtime.failure.lock().expect("embedding failure lock").is_some()) {
                        "Meaning search preparation failed; saved items remain available by keyword. Durable work will retry."
                    } else {
                        "Meaning search is pending; saved items remain available by keyword."
                    }.to_owned());
                }
            }
            Err(error)
                if !req.query.as_ref().is_some_and(BoardQuery::needs_vectors)
                    && crate::write_embed::declaration_failure(&error) =>
            {
                // An unreadable declaration cannot establish which saved vectors are current.
                report.embedding_status = Some(
                    "Meaning search readiness is unavailable; saved items remain available by keyword. Fix the board search declaration.".to_owned(),
                );
            }
            Err(error) => return Err(error),
        }

        let ranked: Option<Ranked> = match (&req.query, vectors) {
            (None, _) => None,
            (Some(BoardQuery::Keyword(text)), _) => Some(
                self.keyword(
                    &head,
                    &board,
                    text,
                    handed_hits,
                    req.every_word,
                    &mut report,
                    deadline,
                )
                .await?,
            ),
            (Some(BoardQuery::Vector(text)), Some(vectors)) => Some(
                self.vector(&head, &board, vectors, text, &mut report, deadline)
                    .await?,
            ),
            (Some(BoardQuery::Mixed { text, weights }), Some(vectors)) => {
                let keyword = self
                    .keyword(
                        &head,
                        &board,
                        text,
                        None,
                        req.every_word,
                        &mut report,
                        deadline,
                    )
                    .await?;
                let vector = self
                    .vector(&head, &board, vectors, text, &mut report, deadline)
                    .await?;
                within(deadline)?;
                Some(fuse(&board, keyword, vector, weights)?)
            }
            (Some(_), None) => return Err(WorkError::VectorSearchUnavailable),
        };

        let mut not_matched = 0;
        let hits: Vec<CardHit> = match ranked {
            None => board
                .cards
                .iter()
                .filter(|c| c.kept)
                .map(|c| hit(c, None, Vec::new()))
                .collect(),
            Some(ranked) => {
                let order = ranked.order(&board, deadline)?;
                not_matched = board.cards.iter().filter(|c| c.kept).count() - order.len();
                ranked_hits(&board, ranked, order, deadline)?
            }
        };
        report.not_matched = not_matched;
        report.board_nodes_decoded = usize::try_from(head.decode_count()).unwrap_or(usize::MAX);

        let positions = hits.len();
        // A token reads stored rows, so an answer showing a decision they do
        // not hold yet could only name a listing other than the one it shows.
        let listing = (req.query.is_none() && ahead.is_empty()).then(|| BoardListing {
            token: listing_token(head.at(), &binding),
            positions,
        });
        if req.count_only {
            let counts = count_rows(hits.iter().map(|hit| (hit.column.as_ref(), &hit.states)));
            return Ok(for_reader(
                req,
                BoardSearchPage {
                    at: head.at(),
                    cards: Vec::new(),
                    matched: positions,
                    truncated: false,
                    next_cursor: None,
                    report,
                    listing,
                    counts: Some(counts),
                },
            ));
        }
        let end = page_end(req.limit, offset, positions);
        let cards: Vec<CardHit> = hits
            .into_iter()
            .skip(offset)
            .take(end.saturating_sub(offset))
            .collect();
        let mut page = page_of(head.at(), cards, positions, end, &binding, report);
        page.listing = listing;
        Ok(for_reader(req, page))
    }

    /// One range of a queryless listing at `at`, or its totals. A position depends on
    /// every card before it, so each read takes one place row per card id the board has
    /// ever held: its cost grows with the cards, on every page. It does not grow with
    /// their threads: only the range's own cards have a title, an activity and a
    /// `waiting` read. Two more reads follow what else changed: a filter or a count on
    /// `waiting` reads the `on` edges of every card the columns keep, and a page behind
    /// the board reads the card rows closed since its pin.
    ///
    /// A decision is read from `settings.db` as it is now, so laying it over the
    /// rows could move a card between two pages: it is only counted, and hides a
    /// card it takes into a private column.
    async fn listing_range(
        &self,
        req: &BoardSearch,
        settings: Option<&SettingsDb>,
        binding: &Binding,
        at: Snapshot,
        offset: usize,
        high: Snapshot,
    ) -> Result<BoardSearchPage, WorkError> {
        let places = self.card_places_starting_at("", at).await?;
        let mut report = BoardSearchReport {
            board_rows_read: places.len(),
            ..BoardSearchReport::default()
        };
        let places: Vec<WorkCardPlace> = places
            .into_iter()
            .filter(|place| !listed_column(place).is_some_and(|c| req.withheld.contains(c)))
            .collect();
        report.on_board = places.len();

        // A filter or a count on `waiting` asks it of every card the columns keep.
        // Anything else asks it only of the cards a range returns.
        let every_waiting = req.count_only
            || req
                .states
                .as_ref()
                .is_some_and(|keep| keep.contains(&CardState::Waiting));
        let waiting = if every_waiting {
            let ids: Vec<NodeId> = places
                .iter()
                .filter(|place| !left_by_columns(req, listed_column(place)))
                .map(|place| place.id.clone())
                .collect();
            self.waiting_at(&ids, at).await?
        } else {
            HashSet::new()
        };

        let mut listed = Vec::new();
        let mut kept_ids = HashSet::new();
        for place in &places {
            let states = card_states(place.archived, waiting.contains(&place.id));
            if left_by_columns(req, listed_column(place)) {
                report.not_in_columns += 1;
            } else if req
                .states
                .as_ref()
                .is_some_and(|keep| !states.iter().any(|s| keep.contains(s)))
            {
                report.not_in_states += 1;
            } else {
                kept_ids.insert(&place.id);
                listed.push((place, states));
            }
        }

        let decided = match settings {
            Some(settings) => {
                let pin = self.recipient_items_head_at(Vec::new(), high).await?;
                DecisionsAhead::read(self, &pin, settings).await?
            }
            None => DecisionsAhead::default(),
        };
        let gone = if req.withheld.is_empty() {
            HashSet::new()
        } else {
            self.gone_private(
                &places,
                &kept_ids,
                (at, high),
                (&decided, settings),
                req,
                &mut report,
            )
            .await?
        };
        report.on_board -= gone.len();
        report.decisions_ahead = decided
            .cards()
            .iter()
            .filter(|card| kept_ids.contains(*card) && !gone.contains(*card))
            .count();

        let positions = listed.len();
        let hidden = listed
            .iter()
            .filter(|(place, _)| gone.contains(&place.id))
            .count();
        let matched = positions - hidden;
        let listing = Some(BoardListing {
            token: listing_token(at, binding),
            positions,
        });
        if req.count_only {
            report.withheld = hidden;
            let counts = count_rows(
                listed
                    .iter()
                    .filter(|(place, _)| !gone.contains(&place.id))
                    .map(|(place, states)| (listed_column(place), states)),
            );
            return Ok(BoardSearchPage {
                at,
                cards: Vec::new(),
                matched,
                truncated: false,
                next_cursor: None,
                report,
                listing,
                counts: Some(counts),
            });
        }

        let end = req
            .limit
            .map_or(positions, |l| offset.saturating_add(l.get()).min(positions));
        let mut shown = Vec::new();
        for (place, states) in listed
            .into_iter()
            .skip(offset)
            .take(end.saturating_sub(offset))
        {
            if gone.contains(&place.id) {
                report.withheld += 1;
            } else {
                shown.push((place, states));
            }
        }
        let cards = self
            .listed_hits(shown, every_waiting, at, &mut report)
            .await?;
        let truncated = end < positions;
        Ok(BoardSearchPage {
            at,
            cards,
            matched,
            truncated,
            next_cursor: truncated.then(|| cursor(at, end, binding)),
            report,
            listing,
            counts: None,
        })
    }

    /// The rows of one range: each card's title from its own stored row at the
    /// pin, when it last moved from its thread, its other fields from its place, and
    /// whether it waits from its thread's edges, unless the filter already asked.
    async fn listed_hits(
        &self,
        shown: Vec<(&WorkCardPlace, Vec<CardState>)>,
        waiting_known: bool,
        at: Snapshot,
        report: &mut BoardSearchReport,
    ) -> Result<Vec<CardHit>, WorkError> {
        use futures::TryStreamExt;

        let ids: Vec<NodeId> = shown.iter().map(|(place, _)| place.id.clone()).collect();
        let rows: Vec<hylla_model::Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, &ids, at)
            .try_collect()
            .await?;
        report.board_rows_read += rows.len();
        let mut titles = HashMap::with_capacity(rows.len());
        for row in &rows {
            titles.insert(row.core.id.clone(), crate::decode(row)?.title);
        }
        report.board_nodes_decoded += rows.len();
        let latest: HashMap<NodeId, Snapshot> = self
            .card_facts_of_at(&ids, at)
            .await?
            .into_iter()
            .map(|fact| (fact.id, fact.thread_latest))
            .collect();
        report.board_rows_read += latest.len();
        let waiting = if waiting_known {
            HashSet::new()
        } else {
            self.waiting_at(&ids, at).await?
        };
        shown
            .into_iter()
            .map(|(place, states)| {
                let (Some(title), Some(latest)) = (titles.remove(&place.id), latest.get(&place.id))
                else {
                    return Err(WorkError::Corrupt {
                        id: place.id.clone(),
                        reason: "a card's place has no stored row at the same pin".to_owned(),
                    });
                };
                Ok(CardHit {
                    id: place.id.clone(),
                    key: place.key.clone(),
                    kind: if place.column.is_some() {
                        CardKind::Board
                    } else {
                        CardKind::RunStep
                    },
                    title,
                    column: listed_column(place).cloned(),
                    states: if waiting.contains(&place.id) {
                        card_states(place.archived, true)
                    } else {
                        states
                    },
                    score: None,
                    reasons: Vec::new(),
                    updated_seq: latest.value() / Snapshot::SCALE,
                })
            })
            .collect()
    }

    /// Which of `cards` carry a question nobody has answered at `at`, read from
    /// edges alone, so no thread text is read to say so.
    async fn waiting_at(
        &self,
        cards: &[NodeId],
        at: Snapshot,
    ) -> Result<HashSet<NodeId>, WorkError> {
        use futures::TryStreamExt;

        let on: Vec<hylla_model::Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                cards,
                true,
                &[WorkEdgeKind::On.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        let mut open = HashMap::new();
        for edge in on {
            match self.kind_in_id(&edge.from) {
                Some(WorkNodeKind::Question) => {
                    open.insert(edge.from, edge.to);
                }
                Some(WorkNodeKind::Comment | WorkNodeKind::Outcome) => {}
                other => {
                    return Err(WorkError::Corrupt {
                        id: edge.from,
                        reason: format!("{other:?} node is `on` a card"),
                    });
                }
            }
        }
        let questions: Vec<NodeId> = open.keys().cloned().collect();
        let answers: Vec<hylla_model::Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                &questions,
                true,
                &[WorkEdgeKind::Answers.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        for answer in answers {
            open.remove(&answer.to);
        }
        Ok(open.into_values().collect())
    }

    /// The kind `id` names under this graph's own artifact.
    /// [`WorkNodeKind::of_id`] reads only the shipped artifact's ids.
    fn kind_in_id(&self, id: &NodeId) -> Option<WorkNodeKind> {
        let rest = id.as_str().strip_prefix(&format!("{}/", self.artifact))?;
        let (segment, _) = rest.split_once('/')?;
        WorkNodeKind::ALL
            .into_iter()
            .find(|kind| kind.segment() == segment)
    }

    /// The cards of `places`, read at the pin, that are in a private column now,
    /// or will be once a decision lands. Only a card whose row closed since the
    /// pin can have moved, and only a card with a decision ahead will, so no other
    /// card is read. One the filters left out stops counting as left out: to this
    /// reader it is not there.
    async fn gone_private(
        &self,
        places: &[WorkCardPlace],
        kept: &HashSet<&NodeId>,
        (at, high): (Snapshot, Snapshot),
        (decided, settings): (&DecisionsAhead, Option<&SettingsDb>),
        req: &BoardSearch,
        report: &mut BoardSearchReport,
    ) -> Result<HashSet<NodeId>, WorkError> {
        let mut changed = decided.cards();
        if at < high {
            let closed = self.closed_since(WorkNodeKind::Card, at, high).await?;
            report.board_rows_read += closed.len();
            changed.extend(closed);
        }
        let listed: HashMap<&NodeId, &WorkCardPlace> =
            places.iter().map(|place| (&place.id, place)).collect();
        let changed: Vec<NodeId> = changed
            .into_iter()
            .filter(|id| listed.contains_key(id))
            .collect();
        let now: HashMap<NodeId, WorkCardPlace> = self
            .card_places_of_at(&changed, high)
            .await?
            .into_iter()
            .map(|place| (place.id.clone(), place))
            .collect();
        report.board_rows_read += now.len();

        let mut gone = HashSet::new();
        for id in changed {
            let column = match now.get(&id) {
                Some(place) => listed_column(place).cloned(),
                None => {
                    let row = self.storage.get_node_at(&self.scope, &id, at).await?;
                    let (last, reads) = self.last_version(&row).await?;
                    report.board_rows_read += 1 + reads;
                    self.column_when_deleted(&id, &last, settings).await?
                }
            };
            if decided
                .column_of(&id, column.as_deref())
                .is_some_and(|column| req.withheld.contains(column))
            {
                if !kept.contains(&id) {
                    if left_by_columns(req, listed_column(listed[&id])) {
                        report.not_in_columns -= 1;
                    } else {
                        report.not_in_states -= 1;
                    }
                }
                gone.insert(id);
            }
        }
        Ok(gone)
    }

    /// The column deleted card `id` was in when it went, `last` being its last version.
    /// A move into a private column revoked its content, and the delete after it gives
    /// that back to no one. A decision recorded and not yet landed does the same, and the
    /// delete closes its request, so the decisions are read as they stood before it. Work
    /// writes land on committed bands, so that is the band below the close.
    ///
    /// # Errors
    /// A damaged decision on this card; a `settings.db` or work read failure.
    async fn column_when_deleted(
        &self,
        id: &NodeId,
        last: &hylla_model::Node,
        settings: Option<&SettingsDb>,
    ) -> Result<Option<String>, WorkError> {
        let column = crate::decode(last)?.column;
        let (Some(settings), Some(closed)) = (settings, last.version.version_end) else {
            return Ok(column);
        };
        let before = Snapshot::committed(closed.value() / Snapshot::SCALE - 1)?;
        let pin = self.recipient_items_head_at(Vec::new(), before).await?;
        let cards = BTreeSet::from([id.clone()]);
        let ahead = DecisionsAhead::read_on_cards(self, &pin, settings, &cards).await?;
        Ok(ahead.column_of(id, column.as_deref()).map(str::to_owned))
    }

    /// The last version of a card deleted since `row`, following its versions from
    /// `row` one at a time, with the rows that read. A run step's column never
    /// changes, so a step private now was private at the pin and is not asked about.
    async fn last_version(
        &self,
        row: &hylla_model::Node,
    ) -> Result<(hylla_model::Node, usize), WorkError> {
        let mut last = row.clone();
        let mut reads = 0;
        while let Some(closed) = last.version.version_end {
            reads += 1;
            match self
                .storage
                .get_node_at(&self.scope, &last.core.id, closed)
                .await
            {
                Ok(next) if next.version.version_start > last.version.version_start => last = next,
                Ok(_) | Err(hylla_storage::StorageError::NodeNotFound { .. }) => break,
                Err(other) => return Err(other.into()),
            }
        }
        Ok((last, reads))
    }

    /// A search [`compact_query`] admits, answered without the whole board.
    /// Every card's compact facts decide every filter and count; then only
    /// the threads of the cards this page returns, or the cards a keyword hit
    /// hangs on, are read, and those cards are read exactly as the whole
    /// board read reads them ([`Board::read`]), so the answer is the same.
    /// [`Compact::Whole`] when those threads cost more than the whole board
    /// read ([`whole_read_is_cheaper`]), or, before the facts are read, when
    /// the keyword hits pass [`WHOLE_READ_FROM_HITS`]: the caller takes that
    /// read instead, with what this one already read.
    ///
    /// `at` is the one pin for every read below, so no filter, hit or thread
    /// sees a write another did not; the caller has checked any cursor
    /// against it, and `offset` is where that cursor's page starts.
    // Each argument is a distinct part of one search's state; bundling them
    // would only rename the list.
    #[allow(clippy::too_many_arguments)]
    async fn stage_compact(
        &self,
        req: &BoardSearch,
        text: Option<&str>,
        settings: Option<&SettingsDb>,
        at: Snapshot,
        offset: usize,
        binding: &Binding,
        deadline: Option<SearchDeadline>,
    ) -> Result<Compact, WorkError> {
        // The keyword drain comes first: with enough hits the whole read is
        // taken, and nothing read below would serve it.
        let drained = match text {
            Some(text) => {
                let asked = Asked::of(text);
                // No bound is known without counting the board's rows, so the
                // largest page is asked: the statement still ends at the last
                // match.
                let found = self
                    .keyword_drain(&sent_words(&asked.whole), at, NonZeroU32::MAX, deadline)
                    .await?;
                // For an agent this count still holds hits hidden from it, so
                // how long its search takes can follow private text. Nothing
                // it is sent does: both reads give it the same page and counts,
                // and its rows read are zero (for_reader). Card
                // wave2-w1-f3-rare-edges-2026-11-06 item 7.
                if found.len() > WHOLE_READ_FROM_HITS {
                    return Ok(Compact::Whole(Handed {
                        at,
                        ahead: None,
                        hits: Some(found),
                    }));
                }
                Some((asked, found))
            }
            None => None,
        };
        // An empty key prefix selects every card.
        let facts = self.card_facts_starting_at("", at).await?;
        // Reading the decisions needs only the pin: the pending requests'
        // own read leaves out every request answered there.
        let pin = self.recipient_items_head_at(Vec::new(), at).await?;
        let ahead = match settings {
            Some(settings) => DecisionsAhead::read(self, &pin, settings).await?,
            None => DecisionsAhead::default(),
        };
        let mut report = BoardSearchReport {
            // The pin reads no rows today (it asks for no ids); its term keeps
            // the count true if it ever does.
            board_rows_read: facts.len() + pin.rows_read(),
            ..BoardSearchReport::default()
        };
        let mut kept: Vec<NodeId> = Vec::new();
        // Cards this reader may have read: every card not withheld. A withheld
        // card's thread is never read, for anyone; the whole board read skips
        // it too, so the answer is the same.
        let mut readable: HashSet<&NodeId> = HashSet::new();
        let mut withheld: HashSet<&NodeId> = HashSet::new();
        for fact in &facts {
            within(deadline)?;
            let column = match &fact.column {
                Some(column) => ahead.column_of(&fact.id, Some(column)).map(str::to_owned),
                None => fact.step_column.clone(),
            };
            // Withheld by the column a decision ahead puts the card in, and
            // before any count, so an agent learns nothing of it.
            if column.as_ref().is_some_and(|c| req.withheld.contains(c)) {
                withheld.insert(&fact.id);
                continue;
            }
            readable.insert(&fact.id);
            report.on_board += 1;
            let state = if fact.archived {
                CardState::Archived
            } else {
                CardState::Active
            };
            if req
                .columns
                .as_ref()
                .is_some_and(|keep| !column.as_ref().is_some_and(|c| keep.contains(c)))
            {
                report.not_in_columns += 1;
            } else if req
                .states
                .as_ref()
                .is_some_and(|keep| !keep.contains(&state))
            {
                report.not_in_states += 1;
            } else {
                kept.push(fact.id.clone());
            }
        }

        let Some((asked, mut found)) = drained else {
            // No query keeps every card, in id order; only this page's cards
            // need their threads, for the states each one shows.
            let matched = kept.len();
            let end = page_end(req.limit, offset, matched);
            let shown: Vec<NodeId> = kept
                .into_iter()
                .skip(offset)
                .take(end.saturating_sub(offset))
                .collect();
            // Unreached while compact_query admits no page past the bound;
            // kept so a change to either still falls back.
            if whole_read_is_cheaper(shown.len(), readable.len()) {
                return Ok(Compact::Whole(Handed {
                    at,
                    ahead: Some(ahead),
                    hits: None,
                }));
            }
            let (board, rows) = self
                .threads_board(&shown, req, &ahead, at, deadline)
                .await?;
            report.board_rows_read += rows;
            let cards = board
                .cards
                .iter()
                .filter(|c| c.kept)
                .map(|c| hit(c, None, Vec::new()))
                .collect();
            return Ok(Compact::Page(Box::new(page_of(
                at, cards, matched, end, binding, report,
            ))));
        };

        let sought = asked.whole.clone();
        // Every count an agent gets back must be the same whether or not a
        // word is on a row hidden from it, or the count tells it the word is
        // there. So an agent's hidden hits are dropped before anything is
        // counted for them: a withheld card's own row at once, from its
        // facts; a row of a withheld card's thread, or the stored words of a
        // card's automatic question, once the edges to its card show what it
        // is. No thread is read for a hidden hit. The rows read are never
        // told to an agent (for_reader), so its read may be chosen here, from
        // hits that still hold private rows, and the walk is skipped when the
        // whole read is taken. Card search-question-text-from-private-ask-2026-11-06.
        if req.agent {
            found.retain(|hit| !withheld.contains(&hit.id));
        }
        // Each hit hangs on one card at most, so this many hits can need that
        // many threads; the walk to find out would cost edges of its own.
        if whole_read_is_cheaper(found.len(), readable.len()) {
            return Ok(Compact::Whole(Handed {
                at,
                ahead: Some(ahead),
                hits: Some(found),
            }));
        }
        let walk = self.walk_hits(&found, req.agent, at, deadline).await?;
        // The agent's hits kept apart, so a fall back below hands the whole
        // read the drain, never hits narrowed by this walk's own judgement.
        let visible: Option<Vec<SearchHit>> = req.agent.then(|| {
            found
                .iter()
                .filter(|hit| {
                    !walk.automatic(&hit.id)
                        && walk
                            .reach([&hit.id])
                            .0
                            .iter()
                            .all(|card| !withheld.contains(card))
                })
                .cloned()
                .collect()
        });
        let (hung_on, edges) = walk.reach(
            visible
                .as_deref()
                .unwrap_or(found.as_slice())
                .iter()
                .map(|hit| &hit.id),
        );
        report.board_rows_read += edges;
        let read: Vec<NodeId> = hung_on
            .into_iter()
            .filter(|card| readable.contains(card))
            .collect();
        if whole_read_is_cheaper(read.len(), readable.len()) {
            return Ok(Compact::Whole(Handed {
                at,
                ahead: Some(ahead),
                hits: Some(found),
            }));
        }
        let (board, rows) = self.threads_board(&read, req, &ahead, at, deadline).await?;
        report.board_rows_read += rows;
        let ranked = self.keyword_ranked(
            &board,
            visible.unwrap_or(found),
            &asked,
            &sought,
            req.every_word,
            &mut report,
            deadline,
        )?;
        let mut order = ranked.order(&board, deadline)?;
        // The facts are the one source of every filter and count. A card the
        // facts did not keep is never returned, even where its thread read
        // shows it otherwise, so `order` is a subset of `kept` and the
        // difference below never underflows.
        let kept_ids: HashSet<&NodeId> = kept.iter().collect();
        order.retain(|idx| kept_ids.contains(&board.cards[*idx].id));
        report.not_matched = kept.len() - order.len();
        let hits = ranked_hits(&board, ranked, order, deadline)?;
        let matched = hits.len();
        if req.count_only {
            let counts = count_rows(hits.iter().map(|hit| (hit.column.as_ref(), &hit.states)));
            return Ok(Compact::Page(Box::new(BoardSearchPage {
                at,
                cards: Vec::new(),
                matched,
                truncated: false,
                next_cursor: None,
                report,
                listing: None,
                counts: Some(counts),
            })));
        }
        let end = page_end(req.limit, offset, matched);
        let cards: Vec<CardHit> = hits
            .into_iter()
            .skip(offset)
            .take(end.saturating_sub(offset))
            .collect();
        Ok(Compact::Page(Box::new(page_of(
            at, cards, matched, end, binding, report,
        ))))
    }

    /// `cards` read from their own threads at `at`, and the rows and edges
    /// read for them. Every filter and count comes from the cards' facts, so
    /// this read counts nothing in the report.
    async fn threads_board(
        &self,
        cards: &[NodeId],
        req: &BoardSearch,
        ahead: &DecisionsAhead,
        at: Snapshot,
        deadline: Option<SearchDeadline>,
    ) -> Result<(Board, usize), WorkError> {
        if cards.is_empty() {
            return Ok((Board::default(), 0));
        }
        let head = self.cards_search_head_at(cards, at).await?;
        let mut uncounted = BoardSearchReport::default();
        let board = Board::read(&head, cards, req, ahead, &mut uncounted, deadline)?;
        Ok((board, head.rows_read()))
    }

    /// The edges from every row of `hits` toward its card at `at`, by up to
    /// [`THREAD_HOPS`] thread edges ([`HitWalk`]). With `causes`, each row's
    /// cause edges are read too, so an automatic question is known before
    /// its card's thread is read.
    async fn walk_hits(
        &self,
        hits: &[SearchHit],
        causes: bool,
        at: Snapshot,
        deadline: Option<SearchDeadline>,
    ) -> Result<HitWalk, WorkError> {
        use futures::TryStreamExt;

        let mut kinds: Vec<String> = THREAD_EDGES
            .iter()
            .map(|kind| kind.as_str().to_owned())
            .collect();
        if causes {
            kinds.push(WorkEdgeKind::CausedBy.as_str().to_owned());
        }
        let mut walk = HitWalk::default();
        let mut seen: HashSet<NodeId> = HashSet::new();
        let mut frontier: Vec<NodeId> = Vec::new();
        let mut reach = |id: NodeId, frontier: &mut Vec<NodeId>| {
            // Each row is followed once, so two hits on one thread cost one walk.
            if seen.insert(id.clone()) && WorkNodeKind::of_id(&id) != Some(WorkNodeKind::Card) {
                frontier.push(id);
            }
        };
        for found in hits {
            within(deadline)?;
            reach(found.id.clone(), &mut frontier);
        }
        for _ in 0..THREAD_HOPS {
            if frontier.is_empty() {
                break;
            }
            let edges: Vec<Edge> = self
                .storage
                .edges_by_ids_at(&self.scope, &frontier, false, &kinds, at)
                .try_collect()
                .await?;
            frontier.clear();
            for edge in edges {
                within(deadline)?;
                if is_thread_edge(&edge) {
                    reach(edge.to.clone(), &mut frontier);
                }
                walk.out.entry(edge.from.clone()).or_default().push(edge);
            }
        }
        Ok(walk)
    }

    /// Every corpus keyword hit on card text in this board's scope at `at`,
    /// drained to the end, `page_rows` a statement.
    async fn keyword_drain(
        &self,
        sent: &str,
        at: Snapshot,
        page_rows: NonZeroU32,
        deadline: Option<SearchDeadline>,
    ) -> Result<Vec<SearchHit>, WorkError> {
        let mut found = Vec::new();
        let mut after = None;
        loop {
            within(deadline)?;
            let page = hylla_search::search(
                self.storage.as_ref(),
                keyword_drain_query(sent, &self.scope, at, page_rows, after),
            )
            .await?;
            // Card 2a593f37 (G1: keyword drain loop written three times, and
            // only one copy guards zero progress): an empty page with a cursor
            // would be asked again forever. The corpus drain in hylla-search
            // has no such guard; one shared drain should own it.
            let next = match page.next_cursor {
                Some(cursor) if page.items.is_empty() => {
                    return Err(WorkError::KeywordPageStalled {
                        query: sent.to_owned(),
                        cursor: cursor.as_str().to_owned(),
                    });
                }
                next => next,
            };
            found.extend(page.items);
            match next {
                Some(next) => after = Some(next),
                None => return Ok(found),
            }
        }
    }

    /// Keyword ranking: every corpus keyword hit on card text in this board's
    /// scope at the pinned write, drained to the end, kept only where a sought
    /// word is in the text, and with `every_word` only on cards holding every
    /// part asked. `drained` is that drain when the compact read already
    /// took it, at `head`'s write, for a query of whole words alone.
    // Each argument is a distinct part of one search's state; bundling them
    // would only rename the list.
    #[allow(clippy::too_many_arguments)]
    async fn keyword(
        &self,
        head: &WorkHead,
        board: &Board,
        text: &str,
        drained: Option<Vec<SearchHit>>,
        every_word: bool,
        report: &mut BoardSearchReport,
        deadline: Option<SearchDeadline>,
    ) -> Result<Ranked, WorkError> {
        let asked = Asked::of(text);
        let sought = asked.sought(board, deadline)?;
        let found = match drained {
            Some(found) => found,
            None => {
                self.keyword_drain(
                    &sent_words(&sought),
                    head.at(),
                    keyword_drain_rows(head.row_count()),
                    deadline,
                )
                .await?
            }
        };
        self.keyword_ranked(board, found, &asked, &sought, every_word, report, deadline)
    }

    /// `found` ranked on `board`: a hit counts only where a sought word is in
    /// the text, and with `every_word` only on cards holding every part asked.
    // Each argument is a distinct part of one search's state; bundling them
    // would only rename the list.
    #[allow(clippy::too_many_arguments)]
    fn keyword_ranked(
        &self,
        board: &Board,
        found: Vec<SearchHit>,
        asked: &Asked,
        sought: &BTreeSet<String>,
        every_word: bool,
        report: &mut BoardSearchReport,
        deadline: Option<SearchDeadline>,
    ) -> Result<Ranked, WorkError> {
        let mut ranked = Ranked::default();
        for found in found {
            within(deadline)?;
            // A hidden row is skipped before any count, so not even the
            // number of its hits reaches the reader. Card
            // search-question-text-from-private-ask-2026-11-06.
            if board.hidden.contains(&found.id) {
                continue;
            }
            report.keyword_hits_read += 1;
            let Some(piece) = board.pieces.get(&found.id) else {
                self.refuse_foreign(&found.id)?;
                continue;
            };
            if !board.cards[piece.card].kept {
                continue;
            }
            // bm25 scores the whole stored row, so a hidden name that
            // matches would raise this score: it says nothing here.
            let score = if piece.hides_names {
                0.0
            } else {
                f64::from(found.score)
            };
            let mut any = false;
            for (field, text) in &piece.fields {
                let terms: Vec<String> = words(text).intersection(sought).cloned().collect();
                if terms.is_empty() {
                    continue;
                }
                any = true;
                ranked.add(
                    piece.card,
                    MatchReason {
                        via: MatchVia::Keyword,
                        field: *field,
                        node: found.id.clone(),
                        score,
                        terms,
                    },
                );
            }
            if !any {
                report.metadata_only_hits += 1;
            }
        }
        if every_word {
            ranked.by_card.retain(|_, (_, reasons)| {
                let held: BTreeSet<&str> = reasons
                    .iter()
                    .flat_map(|r| r.terms.iter().map(String::as_str))
                    .collect();
                asked.all_held(&held)
            });
        }
        Ok(ranked)
    }

    /// Fails the search on a hit from outside this board's artifact and
    /// branch: every leg reads this board's scope alone, so such a hit means
    /// a store ignored the scope, and it is never passed on.
    fn refuse_foreign(&self, id: &NodeId) -> Result<(), WorkError> {
        refuse_foreign(&self.artifact, id)
    }

    /// Query-only embedding keeps item preparation outside search latency.
    async fn vector(
        &self,
        head: &WorkHead,
        board: &Board,
        vectors: &BoardVectors,
        text: &str,
        report: &mut BoardSearchReport,
        deadline: Option<SearchDeadline>,
    ) -> Result<Ranked, WorkError> {
        let store = vectors.graph().storage().as_ref();
        let query = match vectors.embedder().embed(&[text]).await?.pop() {
            Some(EmbedOutcome::Embedded(v)) => v,
            Some(EmbedOutcome::TooLong { tokens, cap }) => {
                return Err(WorkError::QueryTooLong { tokens, cap });
            }
            None => {
                return Err(WorkError::Embedding {
                    model: vectors.embedder().model_id().to_owned(),
                    source: hylla_llm::LlmError::Transport(
                        "the model returned no vector for the query".to_owned(),
                    ),
                });
            }
        };
        // One slot more than every open row: a scan that fills every slot
        // would be one that might have more, and it never can.
        let rows = head.row_count();
        let k = u32::try_from(rows.saturating_add(1))
            .ok()
            .and_then(NonZeroU32::new)
            .ok_or(WorkError::BoardTooLargeForVectorScan { rows })?;
        let scan = || async {
            let hits = hylla_search::vector_search(
                store,
                &query,
                k,
                Some(&self.scope),
                VectorSearchMode::Exact,
            )
            .await?;
            checked_scan(&self.artifact, hits, k, rows)
        };
        let hits = scan().await?;

        let current = self.current_board_embedding_nodes().await?;
        let scored: Vec<(NodeId, f32)> = hits
            .into_iter()
            .filter(|hit| current.contains(&hit.id))
            .map(|hit| (hit.id, hit.score))
            .collect();

        let mut ranked = Ranked::default();
        let mut embedded: HashSet<NodeId> = HashSet::new();
        for (id, score) in scored {
            within(deadline)?;
            if board.hidden.contains(&id) {
                continue;
            }
            let found = Found { id, score };
            let Some(piece) = board.pieces.get(&found.id) else {
                if head.row_of(&found.id).is_err() {
                    report.newer_than_view += 1;
                }
                continue;
            };
            embedded.insert(found.id.clone());
            if !board.cards[piece.card].kept {
                continue;
            }
            // Only each card's nearest piece speaks for it.
            let score = f64::from(found.score);
            let nearer = ranked
                .by_card
                .get(&piece.card)
                .is_none_or(|(best, _)| score > *best);
            if nearer {
                ranked.by_card.insert(
                    piece.card,
                    (
                        score,
                        vec![MatchReason {
                            via: MatchVia::Vector,
                            field: piece.vector_field,
                            node: found.id,
                            score,
                            terms: Vec::new(),
                        }],
                    ),
                );
            }
        }
        let mut refused: Vec<NodeId> = board
            .pieces
            .iter()
            .filter(|(id, piece)| {
                piece.embed.is_some() && board.cards[piece.card].kept && !embedded.contains(*id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        refused.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        report.not_embedded = refused;
        let floor = vectors.min_similarity();
        let near = ranked.by_card.len();
        ranked.by_card.retain(|_, (best, _)| *best >= floor);
        report.below_threshold += near - ranked.by_card.len();
        Ok(ranked)
    }
}

/// The corpus fusion stage over cards: each leg's best score per card is put
/// on the declared range by that leg's own normaliser, then the legs are
/// averaged by their declared weights, a card a leg did not rank counting 0
/// there. The card keeps both legs' reasons.
fn fuse(
    board: &Board,
    keyword: Ranked,
    vector: Ranked,
    weights: &MixedWeights,
) -> Result<Ranked, WorkError> {
    let staged = |ranked: &Ranked| -> Vec<SearchHit> {
        ranked
            .by_card
            .iter()
            .map(|(&card, (score, _))| card_hit(board, card, *score))
            .collect()
    };
    let legs = vec![
        (
            Normalized::from_relevance(
                staged(&keyword),
                weights.relevance_half_saturation,
                weights.base_scale,
            ),
            weights.keyword,
        ),
        (
            Normalized::from_cosine(staged(&vector), weights.base_scale),
            weights.vector,
        ),
    ];
    let fused = hylla_search::fuse(legs).ok_or(WorkError::NoWeightedSearchLeg)?;
    let by_id: HashMap<&NodeId, usize> = board
        .cards
        .iter()
        .enumerate()
        .map(|(idx, card)| (&card.id, idx))
        .collect();
    let mut out = Ranked::default();
    for hit in fused.as_slice() {
        let card = by_id[&hit.id];
        let mut reasons = Vec::new();
        for leg in [&keyword, &vector] {
            if let Some((_, said)) = leg.by_card.get(&card) {
                reasons.extend(said.iter().cloned());
            }
        }
        out.by_card.insert(card, (f64::from(hit.score), reasons));
    }
    Ok(out)
}

/// One card as a fusion-stage hit carrying `score`.
fn card_hit(board: &Board, card: usize, score: f64) -> SearchHit {
    let card = &board.cards[card];
    // The legs' own scores are `f32`; this is their best, widened and back.
    #[allow(clippy::cast_possible_truncation)]
    let score = score as f32;
    SearchHit {
        id: card.id.clone(),
        kind: WorkNodeKind::Card.as_str().into(),
        name: card.key.as_str().into(),
        language: None,
        score,
        veracity: None,
        matched_facet: None,
        approximate: None,
        match_tier: MatchTier::Blended,
        explored: None,
    }
}

/// The cards `order` names, best first, each with its reasons best first.
fn ranked_hits(
    board: &Board,
    mut ranked: Ranked,
    order: Vec<usize>,
    deadline: Option<SearchDeadline>,
) -> Result<Vec<CardHit>, WorkError> {
    let mut hits = Vec::with_capacity(order.len());
    for idx in order {
        within(deadline)?;
        let (score, mut reasons) = ranked
            .by_card
            .remove(&idx)
            .unwrap_or((f64::NEG_INFINITY, Vec::new()));
        reasons.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.node.as_str().cmp(b.node.as_str()))
        });
        hits.push(hit(&board.cards[idx], Some(score), reasons));
    }
    Ok(hits)
}

fn hit(card: &Card, score: Option<f64>, reasons: Vec<MatchReason>) -> CardHit {
    CardHit {
        id: card.id.clone(),
        key: card.key.clone(),
        kind: card.kind,
        title: card.title.clone(),
        column: card.column.clone(),
        states: card.states.clone(),
        score,
        reasons,
        updated_seq: card.updated_seq,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::EmbeddingFacet;

    #[test]
    fn words_split_on_anything_but_letters_and_digits_and_fold_case_and_accents() {
        let got: Vec<String> = words("Fix the FTS5 board-search, now! CAFÉ")
            .into_iter()
            .collect();
        assert_eq!(
            got,
            ["board", "cafe", "fix", "fts5", "now", "search", "the"]
                .map(str::to_owned)
                .to_vec()
        );
        assert!(words(" -- !! ").is_empty());
    }

    #[test]
    fn unique_words_keep_the_ordered_token_grammar() {
        for text in [
            "CAFÉ café CAFE Cafe cafe CAFÉ",
            "İ i I ı ß SS élève ÉLÈVE 123 123",
            "board-search board_search board.search",
            " -- !! ",
        ] {
            assert_eq!(words(text), word_list(text).into_iter().collect(), "{text}");
        }
        let repeated = "board fixture CAFÉ content ".repeat(4_800);
        assert_eq!(words(&repeated), words("board fixture CAFÉ content"));
    }

    /// Each keyword page re-runs the whole match, so the drain asks for more
    /// rows than the pin holds, over card text alone, at the pinned write.
    #[test]
    fn the_keyword_drain_asks_for_the_whole_match_of_card_text_at_the_pinned_write() {
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
        let at = Snapshot::new(7);
        let rows = keyword_drain_rows(70_000);
        let query = keyword_drain_query("board", &scope, at, rows, None);
        assert_eq!(query.page_rows.map(NonZeroU32::get), Some(70_001));
        assert_eq!(keyword_drain_rows(0).get(), 1);
        assert_eq!(keyword_drain_rows(usize::MAX).get(), u32::MAX);
        let kinds: Vec<&str> = query.kinds.iter().map(|k| k.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "work.card",
                "work.comment",
                "work.question",
                "work.answer",
                "work.outcome",
                "work.attachment"
            ]
        );
        assert_eq!(query.kind, None);
        assert_eq!(query.snapshot, Some(SnapshotPredicate::At(at)));
        assert_eq!(query.scope, Some(scope));
    }

    /// Only a search whose every filter and count the cards' facts decide
    /// skips the whole board: a word still being typed, Waiting and meaning
    /// each need it. With no query, so does a page larger than the bound, or
    /// none, which is decided before any read.
    #[test]
    fn only_whole_words_or_no_query_without_waiting_skip_the_whole_board() {
        let page = NonZeroUsize::new(COMPACT_ALWAYS_UP_TO);
        let req = |query: Option<BoardQuery>, states: Option<&[CardState]>| BoardSearch {
            query,
            states: states.map(|s| s.iter().copied().collect()),
            limit: page,
            ..BoardSearch::default()
        };
        let kw = |t: &str| Some(BoardQuery::Keyword(t.to_owned()));
        assert_eq!(compact_query(&req(None, None)), Some(None));
        for limit in [None, NonZeroUsize::new(COMPACT_ALWAYS_UP_TO + 1)] {
            let whole = BoardSearch {
                limit,
                ..req(None, None)
            };
            assert_eq!(compact_query(&whole), None, "{limit:?}");
            let word = BoardSearch {
                limit,
                ..req(kw("egret "), None)
            };
            assert_eq!(compact_query(&word), Some(Some("egret ")), "{limit:?}");
        }
        assert_eq!(
            compact_query(&req(kw("egret "), None)),
            Some(Some("egret "))
        );
        assert_eq!(
            compact_query(&req(kw("egret."), None)),
            Some(Some("egret."))
        );
        assert_eq!(
            compact_query(&req(kw("egret "), Some(&[CardState::Archived]))),
            Some(Some("egret "))
        );
        assert_eq!(compact_query(&req(kw("egret"), None)), None);
        assert_eq!(compact_query(&req(None, Some(&[CardState::Waiting]))), None);
        assert_eq!(
            compact_query(&req(
                kw("egret "),
                Some(&[CardState::Active, CardState::Waiting])
            )),
            None
        );
        assert_eq!(
            compact_query(&req(Some(BoardQuery::Vector("egret ".into())), None)),
            None
        );
    }

    #[test]
    fn an_expired_deadline_stops_a_cpu_loop_and_a_live_one_does_not() {
        let start = std::time::Instant::now();
        assert!(within(None).is_ok());
        let live = SearchDeadline::new(start, 60_000).expect("deadline");
        assert!(within(Some(live)).is_ok());
        let past = start
            .checked_sub(std::time::Duration::from_millis(10))
            .expect("a past instant");
        let spent = SearchDeadline::new(past, 1).expect("deadline");
        assert!(matches!(
            within(Some(spent)),
            Err(WorkError::SearchDeadlineExceeded { budget_ms: 1, .. })
        ));
    }

    fn scanned(artifact: &ArtifactRef, n: usize) -> Vec<SearchHit> {
        (0..n)
            .map(|i| SearchHit {
                id: hylla_model::NodeIdBuilder::new(artifact)
                    .segment(format!("card/c{i}"))
                    .build(),
                kind: "work.Card".into(),
                name: format!("c{i}").into(),
                language: None,
                score: 0.5,
                veracity: None,
                matched_facet: Some(EmbeddingFacet::Content),
                approximate: Some(false),
                match_tier: MatchTier::Blended,
                explored: None,
            })
            .collect()
    }

    /// A scan that ignored the scope comes back both foreign and full. The
    /// leak is what it reports, never "board too large".
    #[test]
    fn a_leaked_vector_scan_is_refused_as_out_of_scope_before_its_size() {
        let own = ArtifactRef::new("hylla.work", "main").expect("artifact");
        let other = ArtifactRef::new("hylla.work", "feature").expect("artifact");
        let k = NonZeroU32::new(3).expect("non-zero");
        let rows = 2;

        // Full and foreign: out of scope, naming the foreign row.
        let mut leaked = scanned(&own, 1);
        leaked.extend(scanned(&other, 3));
        let err = checked_scan(&own, leaked, k, rows).expect_err("leak");
        assert!(
            matches!(&err, WorkError::SearchOutOfScope { id } if id.as_str().starts_with("hylla.work@feature/")),
            "{err:?}"
        );
        // Controls: full and own is too large; within k and own passes.
        assert!(matches!(
            checked_scan(&own, scanned(&own, 3), k, rows),
            Err(WorkError::BoardTooLargeForVectorScan { rows: 2 })
        ));
        assert_eq!(
            checked_scan(&own, scanned(&own, 2), k, rows)
                .expect("fits")
                .len(),
            2
        );
    }

    #[test]
    fn a_cursor_round_trips_and_a_foreign_one_is_refused() {
        let at = Snapshot::committed(7).expect("snapshot");
        let binding = Binding {
            request: "r".to_owned(),
            private: "p".to_owned(),
        };
        assert_eq!(
            parse_cursor(&cursor(at, 40, &binding)).expect("parses"),
            Pin {
                at,
                offset: 40,
                binding: binding.clone()
            }
        );
        assert_eq!(
            parse_listing(&listing_token(at, &binding), Some(3)).expect("parses"),
            Pin {
                at,
                offset: 3,
                binding
            }
        );
        for bad in [
            "",
            "board-search:1",
            "board-search:x:1",
            "other:1:2",
            "board-search:1:2:3",
            "board-search:x:1:r:p",
            "board-search:7000000:x:r:p",
            "board-search:-1000000:1:r:p",
            "board-search:7000001:1:r:p",
            "board-search:7000000:1:r:p:more",
        ] {
            assert!(
                matches!(parse_cursor(bad), Err(WorkError::BadSearchCursor { .. })),
                "{bad:?}"
            );
        }
        for bad in [
            "",
            "board-listing:1",
            "board-listing:x:r:p",
            "board-listing:7000001:r:p",
            "board-search:7000000:1:r:p",
        ] {
            assert!(
                matches!(
                    parse_listing(bad, None),
                    Err(WorkError::BadSearchCursor { .. })
                ),
                "{bad:?}"
            );
        }
    }

    /// Filters, query text, mode and the private columns all bind a token, and
    /// no token shows the query or the path.
    #[test]
    fn a_binding_covers_the_request_and_shows_nothing_of_it() {
        let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
        let base = BoardSearch::default();
        let of = |req: &BoardSearch| Binding::of(req, &artifact, None);
        let was = of(&base);
        for changed in [
            BoardSearch {
                columns: Some(BTreeSet::from(["a".to_owned()])),
                ..base.clone()
            },
            BoardSearch {
                states: Some(BTreeSet::from([CardState::Active])),
                ..base.clone()
            },
            BoardSearch {
                query: Some(BoardQuery::Keyword("heron".to_owned())),
                ..base.clone()
            },
            BoardSearch {
                query: Some(BoardQuery::Vector("heron".to_owned())),
                ..base.clone()
            },
            BoardSearch {
                every_word: true,
                ..base.clone()
            },
        ] {
            assert_ne!(of(&changed).request, was.request, "{changed:?}");
            assert_eq!(of(&changed).private, was.private);
        }
        let private = BoardSearch {
            withheld: BTreeSet::from(["drafts".to_owned()]),
            ..base.clone()
        };
        assert_eq!(of(&private).request, was.request);
        assert_ne!(of(&private).private, was.private);
        assert_ne!(
            Binding::of(&base, &artifact, Some(camino::Utf8Path::new("/a/work.db"))).request,
            was.request
        );
        let token = listing_token(
            Snapshot::committed(7).expect("snapshot"),
            &Binding::of(
                &BoardSearch {
                    query: Some(BoardQuery::Keyword("heron".to_owned())),
                    ..base
                },
                &artifact,
                Some(camino::Utf8Path::new("/a/work.db")),
            ),
        );
        assert!(
            !token.contains("heron") && !token.contains("work.db"),
            "{token}"
        );
    }
}
