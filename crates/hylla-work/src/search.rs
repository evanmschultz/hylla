//! One search over the board: which cards, by column and by state, and which
//! of them match words, meaning, or both, answered by one call.
//!
//! The board is read at one pinned write, so every filter, every match and
//! every page sees the same board. A search reads only what its answer names
//! ([`narrow`]): where every card sits, for the filters and counts, the rows
//! the keyword index finds, and the cards it returns. A search by meaning also
//! walks every card's thread by its edges, since it ranks every piece of text,
//! and reads the rows of only the pieces that hold no vector.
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
//! never returned. A query of one word, while nothing follows it, matches any
//! word it begins, so a search typed a letter at a time finds as it goes; in a
//! query of several words every word matches whole.
//!
//! VECTOR ranks every card by its nearest piece of text, each piece its own
//! embedded unit, and returns only cards at or above the similarity threshold
//! declared for the model: each model scores on its own scale, so no one
//! number fits them all. It embeds the query alone and writes nothing: the
//! board's embed worker embeds each piece after it is written, and a shown
//! piece with no vector (waiting for the worker, held by policy, or failed)
//! is counted in the report, never ranked. A comment is
//! embedded and scored only when `board.search` turns `embed_comments` on; a
//! board-change line never is.
//!
//! MIXED is the corpus fusion stage over both legs as above, the threshold
//! included: each card's best keyword and best vector score is put on the one
//! declared range, then averaged by the declared leg weights.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::{NonZeroU32, NonZeroUsize};

use hylla_model::{
    ArtifactRef, BaseScale, Cursor, MatchTier, NodeId, PositiveWeight, Scope, SearchHit,
    SearchQuery, Snapshot, SnapshotPredicate, UnitWeight, VectorSearchMode,
};
use hylla_search::Normalized;
use hylla_settings::SettingsDb;
use hylla_storage::StorageError;
use serde::{Deserialize, Serialize};

use crate::settings_request::DecisionsAhead;

use crate::embed::BoardVectors;
use crate::head::WorkHead;
use crate::{WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};

mod entries;
mod entry_page;
mod fold;
mod narrow;
mod steps;

pub use steps::{SearchRows, SearchStep, SearchSteps};

pub use entries::{EntriesFound, EntryWords};
pub use entry_page::{EntryAsk, EntryPage, EntryPageError, EntryShown};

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
    /// Columns whose cards this search never reads: the person's own, when an
    /// agent searches. Their cards are neither returned nor counted.
    pub withheld: BTreeSet<String>,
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

#[cfg(test)]
#[derive(Default)]
pub(crate) struct ScanPause {
    hits: std::sync::OnceLock<Vec<SearchHit>>,
    pub(crate) scanned: tokio::sync::Notify,
    pub(crate) resume: tokio::sync::Notify,
}

#[cfg(test)]
mod generation_scan_test;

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
    /// Kept by the filters, matched by no part of the query. When the
    /// count of matches is a floor, only the cards whose every hit was read.
    pub not_matched: usize,
    /// Keyword index hits holding no query word in the card text itself,
    /// such as a word found only in stored metadata (author, ids); never
    /// returned. When the count of matches is a floor, only the hits read.
    /// Only the person's read carries this count: stored metadata can hold
    /// what an agent may not see, and the person may see all of it.
    pub metadata_only_hits: usize,
    /// Pieces of text this search embedded: always 0, since a search embeds
    /// its query alone ([`not_embedded_yet`](Self::not_embedded_yet) counts
    /// what waits for the board's embed worker).
    pub embedded_now: usize,
    /// Pieces of text on kept cards with no vector because the model's
    /// declared input cap refuses them; vector search cannot reach them.
    pub not_embedded: Vec<NodeId>,
    /// Pieces of text on kept cards, shown to the caller, that score by
    /// meaning but hold no vector and were not refused by the model's input
    /// cap, so meaning cannot rank them. Each one waits for the board's embed
    /// worker, is held from the model by policy (such as a private or
    /// undeclared column), or failed after its tries; only the first kind is
    /// sure to arrive.
    #[serde(default)]
    pub not_embedded_yet: usize,
    /// Vector hits on nodes written after the pinned write, left out.
    pub newer_than_view: usize,
    /// Pieces of text that changed while this search embedded them: always
    /// empty, since a search embeds no piece of text.
    #[serde(default)]
    pub changed_while_embedding: Vec<NodeId>,
    /// Kept cards whose nearest piece is under the model's declared
    /// similarity threshold, so meaning did not return them.
    #[serde(default)]
    pub below_threshold: usize,
    /// Node and edge rows read to see the board at the pinned write: the
    /// search's own cost, counted so a change to it can be compared.
    #[serde(default)]
    pub board_rows_read: usize,
    /// Keyword index hits read, across every page drained.
    #[serde(default)]
    pub keyword_hits_read: usize,
    /// A paged search could not read its keyword hits best first, since the
    /// store named a page of them it had read already, so it read every hit
    /// instead.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub narrow_fell_back: bool,
    /// How far past its budget a search's own write ended, in milliseconds:
    /// always `None`, since a search writes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication_overrun_ms: Option<u128>,
}

/// One page of a board search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardSearchPage {
    /// The write the board was read at.
    pub at: Snapshot,
    /// This page's cards, best first.
    pub cards: Vec<CardHit>,
    /// How many cards matched, across all pages.
    pub matched: MatchCount,
    /// `true` when more matches follow this page.
    pub truncated: bool,
    /// Pass as `after` for the next page.
    pub next_cursor: Option<String>,
    /// What was left out and why.
    pub report: BoardSearchReport,
}

/// How many cards a search matched. A paged keyword search reads its hits
/// best first and stops once its page is sure and one more card is found,
/// so it knows only a floor; its page is the page the whole count gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchCount {
    /// Every card that matched.
    Exactly(usize),
    /// At least this many matched, and more may have.
    AtLeast(usize),
}

impl MatchCount {
    /// The cards known to match: the whole count, or the floor.
    #[must_use]
    pub fn known(self) -> usize {
        match self {
            Self::Exactly(n) | Self::AtLeast(n) => n,
        }
    }
}

/// One absolute budget shared by a search's setup and its ranking.
#[derive(Clone, Copy, Debug)]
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
            timings: String::new(),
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

const CURSOR_PREFIX: &str = "board-search";

/// Keyword hits read per index page. The drain reads every page, and each page
/// re-runs the whole match, so a small page makes the drain quadratic.
const KEYWORD_DRAIN_PAGE_ROWS: NonZeroU32 = NonZeroU32::new(4096).expect("4096 is not zero");

/// The narrow search's keyword page: every hit in one statement. Each page
/// re-runs the match and sorts every hit before its own, so the last of many
/// pages already holds them all; one page runs the match once.
const KEYWORD_ONE_PAGE_ROWS: NonZeroU32 = NonZeroU32::MAX;

/// One page of the keyword drain, at the pinned write.
fn keyword_drain_query(
    sent: &str,
    scope: &Scope,
    at: Snapshot,
    after: Option<Cursor>,
    page_rows: NonZeroU32,
) -> SearchQuery {
    SearchQuery {
        query: sent.to_owned(),
        scope: Some(scope.clone()),
        snapshot: Some(SnapshotPredicate::At(at)),
        after,
        page_rows: Some(page_rows),
        ..SearchQuery::default()
    }
}

/// Tries one search makes while the board keeps closing rows its keyword read
/// saw: a person's search waits out a write or two, never a stream of them.
const PIN_TRIES: usize = 3;

/// Whether `error` is the keyword index refusing a pin the board has moved
/// past, by either way it reaches the search.
fn pin_outrun(error: &WorkError) -> bool {
    matches!(
        error,
        WorkError::Storage(StorageError::KeywordPinOutrun { .. })
            | WorkError::Search(hylla_search::SearchError::Storage(
                StorageError::KeywordPinOutrun { .. }
            ))
    )
}

fn cursor(at: Snapshot, offset: usize) -> String {
    format!("{CURSOR_PREFIX}:{}:{offset}", at.value())
}

/// A declared meaning leg can be pending without a reader at the model's width.
#[derive(Clone, Copy)]
pub(crate) enum Meaning<T> {
    Ready(T),
    Pending { comments: bool },
}

impl<T> Meaning<T> {
    pub(crate) fn as_ref(&self) -> Meaning<&T> {
        match self {
            Self::Ready(vectors) => Meaning::Ready(vectors),
            Self::Pending { comments } => Meaning::Pending {
                comments: *comments,
            },
        }
    }
}

/// How much of the board a search reads.
#[derive(Clone, Copy)]
enum Read {
    /// Only what its answer names ([`narrow`]).
    Narrow,
    /// Every open row and edge.
    Whole,
}

/// Where a run of keyword reads goes after one read, by the cursor it
/// returned.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NextRead {
    /// Read on from this cursor.
    From(Cursor),
    /// Every hit is read.
    Done,
    /// The cursor names a page this run read already: reading on would never
    /// end, and stopping would leave the list short.
    Repeats,
}

/// The cursors one run of keyword reads has followed, so a page's cursor
/// always advances: one that would repeat ends the paging.
#[derive(Debug, Default)]
struct Followed(HashSet<Cursor>);

impl Followed {
    fn next(&mut self, next: Option<Cursor>) -> NextRead {
        match next {
            None => NextRead::Done,
            Some(cursor) if self.0.insert(cursor.clone()) => NextRead::From(cursor),
            Some(_) => NextRead::Repeats,
        }
    }
}

/// Where the page that starts at `offset` ends, out of `matched`.
fn page_end(limit: Option<NonZeroUsize>, offset: usize, matched: usize) -> usize {
    limit.map_or(matched, |l| offset.saturating_add(l.get()).min(matched))
}

/// One page of `matched` cards: `cards`, ending at `end`. A floor that
/// passes `end` names a card after the page.
fn page_of(
    at: Snapshot,
    cards: Vec<CardHit>,
    matched: MatchCount,
    end: usize,
    report: BoardSearchReport,
) -> BoardSearchPage {
    let truncated = end < matched.known();
    BoardSearchPage {
        at,
        cards,
        matched,
        truncated,
        next_cursor: truncated.then(|| cursor(at, end)),
        report,
    }
}

/// Every card the search returns, best first, each with its score and its
/// reasons best first: with no query, every kept card in id order. Counts
/// the kept cards no part of the query matched.
fn matches(
    board: &Board,
    ranked: Option<Ranked>,
    report: &mut BoardSearchReport,
) -> Vec<(usize, Option<f64>, Vec<MatchReason>)> {
    let Some(mut ranked) = ranked else {
        report.not_matched = 0;
        return board
            .cards
            .iter()
            .enumerate()
            .filter(|(_, c)| c.kept)
            .map(|(idx, _)| (idx, None, Vec::new()))
            .collect();
    };
    let order = ranked.order(board);
    report.not_matched = board.cards.iter().filter(|c| c.kept).count() - order.len();
    order
        .into_iter()
        .map(|idx| {
            let (score, mut reasons) = ranked
                .by_card
                .remove(&idx)
                .unwrap_or((f64::NEG_INFINITY, Vec::new()));
            best_first(&mut reasons);
            (idx, Some(score), reasons)
        })
        .collect()
}

/// One card's reasons, best first, the node breaking a tie.
fn best_first(reasons: &mut [MatchReason]) {
    reasons.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.node.as_str().cmp(b.node.as_str()))
    });
}

/// Whether `req`'s filters keep a card in `column` and `states`, counting a
/// card they leave out against the first filter that does.
fn kept_by(
    req: &BoardSearch,
    column: Option<&String>,
    states: &[CardState],
    report: &mut BoardSearchReport,
) -> bool {
    if req
        .columns
        .as_ref()
        .is_some_and(|keep| !column.is_some_and(|c| keep.contains(c)))
    {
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
    }
}

fn parse_cursor(raw: &str) -> Result<(i64, usize), WorkError> {
    let bad = || WorkError::BadSearchCursor {
        cursor: raw.to_owned(),
    };
    let mut parts = raw.split(':');
    let (Some(CURSOR_PREFIX), Some(at), Some(offset), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad());
    };
    Ok((
        at.parse().map_err(|_| bad())?,
        offset.parse().map_err(|_| bad())?,
    ))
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

/// The words of `text` as the match check compares them: the words the
/// full-text index holds for it ([`fold`]).
fn words(text: &str) -> BTreeSet<String> {
    // Repeated body words need normalization only once, not once per occurrence.
    text.split(|c: char| !fold::in_word(c))
        .filter(|word| !word.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(fold::fold)
        .filter(|word| !word.is_empty())
        .collect()
}

/// [`words`] in the order they are written, repeats kept.
fn word_list(text: &str) -> Vec<String> {
    text.split(|c: char| !fold::in_word(c))
        .map(fold::fold)
        .filter(|w| !w.is_empty())
        .collect()
}

/// What a keyword query asks of the text. A person searches as they type, so
/// a query of one word, while nothing follows it, may be only the start of
/// the word they mean: it matches any word that begins with it. A word
/// followed by a space or a mark, and every word of a query of several words,
/// matches whole, so a long query never reads the words its last one begins.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    whole: BTreeSet<String>,
    prefix: Option<String>,
}

impl Asked {
    fn of(text: &str) -> Self {
        Self::read(text, false)
    }

    /// As [`Self::of`], but the last word, while nothing follows it, is a
    /// beginning however many words come before it, as a picker reads what
    /// is typed.
    fn last_typed(text: &str) -> Self {
        Self::read(text, true)
    }

    fn read(text: &str, last_of_several: bool) -> Self {
        let mut list = word_list(text);
        // Typing when the text ends inside a word that holds a letter or
        // digit, and that word is the only one unless `last_of_several`.
        let typing = (last_of_several || list.len() == 1)
            && text
                .rsplit(|c: char| !fold::in_word(c))
                .next()
                .is_some_and(|last| !fold::fold(last).is_empty());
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
    fn sought(&self, board: &Board) -> BTreeSet<String> {
        let mut sought = self.whole.clone();
        if let Some(prefix) = &self.prefix {
            sought.insert(prefix.clone());
            for piece in board.pieces.values() {
                for (_, text) in &piece.fields {
                    sought.extend(
                        words(text)
                            .into_iter()
                            .filter(|w| w.starts_with(prefix.as_str())),
                    );
                }
            }
        }
        sought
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

/// One card as the search sees it.
struct Card {
    id: NodeId,
    key: String,
    kind: CardKind,
    title: Option<String>,
    column: Option<String>,
    states: Vec<CardState>,
    kept: bool,
}

/// A node holding text of one card.
pub(crate) struct Piece {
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

impl Piece {
    /// The text this piece's vector is made from and a vector search scores;
    /// a comment has none unless `board.search` turns comments on.
    pub(crate) fn embedded(&self, comments: bool) -> Option<&str> {
        if self.vector_field == MatchField::Comment && !comments {
            return None;
        }
        self.embed.as_deref()
    }
}

struct Board {
    cards: Vec<Card>,
    pieces: HashMap<NodeId, Piece>,
}

pub(crate) fn joined(title: Option<&str>, body: &str) -> String {
    match title {
        Some(title) => format!("{title}\n\n{body}"),
        None => body.to_owned(),
    }
}

impl Board {
    /// The cards at `head` with every decision in `ahead` laid over them, as
    /// every board read shows them: a decided request no longer waits, and
    /// its card is in the column the answer's write will put it in.
    fn read(
        head: &WorkHead,
        req: &BoardSearch,
        ahead: &DecisionsAhead,
        report: &mut BoardSearchReport,
    ) -> Result<Self, WorkError> {
        let mut board = Self {
            cards: Vec::new(),
            pieces: HashMap::new(),
        };
        for id in head.ids_of(WorkNodeKind::Card) {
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
                continue;
            }
            let idx = board.cards.len();
            let key = head.key(&id)?.to_owned();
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
            for from in head.sources_into(&id, WorkEdgeKind::On) {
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
                        thread.push((answer, text_piece(idx, MatchField::Answer, &node)));
                    }
                }
                thread.push((from, text_piece(idx, field, &on)));
            }
            let holders: Vec<NodeId> = thread.iter().map(|(id, _)| id.clone()).collect();
            for holder in holders {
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

            let mut states = vec![if node.archived {
                CardState::Archived
            } else {
                CardState::Active
            }];
            if waiting {
                states.push(CardState::Waiting);
            }
            states.sort();
            let kept = kept_by(req, column.as_ref(), &states, report);
            board.cards.push(Card {
                id,
                key,
                kind,
                title: node.title,
                column,
                states,
                kept,
            });
        }
        report.on_board = board.cards.len();
        Ok(board)
    }
}

/// A board-change line ("Moved from Ready to Running",
/// [`crate::WorkNode::is_board_change`]) is the card's history, not its
/// thread, and no one's words: every search reads it as holding no text, so
/// it is never embedded, matches nothing and lends no word to a prefix.
pub(crate) fn text_piece(card: usize, field: MatchField, node: &WorkNode) -> Piece {
    if node.is_board_change() {
        return Piece {
            card,
            fields: Vec::new(),
            embed: None,
            vector_field: field,
            hides_names: false,
        };
    }
    let text = joined(node.title.as_deref(), &node.body);
    Piece {
        card,
        embed: Some(text.clone()),
        fields: vec![(field, text)],
        vector_field: field,
        hides_names: !node.private_place_fields().is_empty(),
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
    fn order(&self, board: &Board) -> Vec<usize> {
        let mut cards: Vec<usize> = self.by_card.keys().copied().collect();
        cards.sort_by(|a, b| {
            self.by_card[b]
                .0
                .total_cmp(&self.by_card[a].0)
                .then_with(|| board.cards[*a].id.as_str().cmp(board.cards[*b].id.as_str()))
        });
        cards
    }
}

impl WorkGraph {
    /// Runs one board search: filters, then the query if any, then one page.
    ///
    /// `vectors` serves vector and mixed queries; a keyword query or none
    /// needs it not. A vector or mixed query embeds its own text through
    /// `vectors` and ranks only the vectors stored; the report counts each
    /// piece that holds none yet.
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
        self.search_board_timed(req, vectors, settings, &SearchSteps::default())
            .await
    }

    /// [`search_board_deciding`](Self::search_board_deciding), recording in
    /// `steps` how long each step took and the rows each part read.
    ///
    /// # Errors
    /// As [`search_board_deciding`](Self::search_board_deciding).
    pub async fn search_board_timed(
        &self,
        req: &BoardSearch,
        vectors: Option<&BoardVectors>,
        settings: Option<&SettingsDb>,
        steps: &SearchSteps,
    ) -> Result<BoardSearchPage, WorkError> {
        self.search_board_before(req, vectors.map(Meaning::Ready), settings, None, steps)
            .await
    }

    /// A keyword search, or one with no query, as
    /// [`search_board_deciding`](Self::search_board_deciding) answers it, read
    /// from the whole board ([`WorkGraph::head`]). The search itself reads only
    /// what its answer names and must answer exactly as this does; this is
    /// what holds it to that.
    ///
    /// # Errors
    /// As [`search_board_deciding`](Self::search_board_deciding);
    /// [`WorkError::VectorSearchUnavailable`] for a query by meaning.
    #[doc(hidden)]
    pub async fn search_board_whole_read(
        &self,
        req: &BoardSearch,
        settings: Option<&SettingsDb>,
    ) -> Result<BoardSearchPage, WorkError> {
        self.search_board_whole_read_by_meaning(req, None, settings)
            .await
    }

    /// [`search_board_whole_read`](Self::search_board_whole_read) for any
    /// query, a search by meaning through `vectors` included.
    ///
    /// # Errors
    /// As [`search_board_deciding`](Self::search_board_deciding).
    #[doc(hidden)]
    pub async fn search_board_whole_read_by_meaning(
        &self,
        req: &BoardSearch,
        vectors: Option<&BoardVectors>,
        settings: Option<&SettingsDb>,
    ) -> Result<BoardSearchPage, WorkError> {
        self.stage_search_board(
            req,
            vectors.map(Meaning::Ready),
            settings,
            Read::Whole,
            &SearchSteps::default(),
        )
        .await
    }

    pub(crate) async fn search_board_before(
        &self,
        req: &BoardSearch,
        vectors: Option<Meaning<&BoardVectors>>,
        settings: Option<&SettingsDb>,
        deadline: Option<SearchDeadline>,
        steps: &SearchSteps,
    ) -> Result<BoardSearchPage, WorkError> {
        let staged = self.stage_search_board(req, vectors, settings, Read::Narrow, steps);
        match deadline {
            Some(deadline) => deadline.run(staged).await,
            None => staged.await,
        }
    }

    /// [`stage_search_board_once`](Self::stage_search_board_once), from a
    /// fresh pin again each time the keyword index says the board closed a
    /// row it saw after its pin. Only a Compact file's index, which keeps open
    /// rows alone, says so; after [`PIN_TRIES`] tries the refusal is returned.
    async fn stage_search_board(
        &self,
        req: &BoardSearch,
        vectors: Option<Meaning<&BoardVectors>>,
        settings: Option<&SettingsDb>,
        read: Read,
        steps: &SearchSteps,
    ) -> Result<BoardSearchPage, WorkError> {
        let mut tries = 1;
        loop {
            steps.restart();
            match self
                .stage_search_board_once(req, vectors, settings, read, steps)
                .await
            {
                Err(error) if pin_outrun(&error) && tries < PIN_TRIES => tries += 1,
                staged => return staged,
            }
        }
    }

    async fn stage_search_board_once(
        &self,
        req: &BoardSearch,
        vectors: Option<Meaning<&BoardVectors>>,
        settings: Option<&SettingsDb>,
        read: Read,
        steps: &SearchSteps,
    ) -> Result<BoardSearchPage, WorkError> {
        let offset = match &req.after {
            Some(raw) => Some(parse_cursor(raw)?),
            None => None,
        };
        if let Some(query) = &req.query {
            if words(query.text()).is_empty() {
                return Err(WorkError::EmptyQuery);
            }
            if query.needs_vectors() && vectors.is_none() {
                return Err(WorkError::VectorSearchUnavailable);
            }
        }
        if matches!(read, Read::Narrow) {
            return self
                .stage_narrow(req, req.query.as_ref(), vectors, settings, offset, steps)
                .await;
        }
        let head = self.head().await?;
        let offset = match offset {
            Some((at, _)) if at != head.at().value() => {
                return Err(WorkError::SearchCursorStale {
                    cursor_at: at,
                    board_at: head.at().value(),
                });
            }
            Some((_, offset)) => offset,
            None => 0,
        };
        let mut report = BoardSearchReport {
            board_rows_read: head.row_count() + head.edge_count(),
            ..BoardSearchReport::default()
        };
        let ahead = match settings {
            Some(settings) => DecisionsAhead::read(self, &head, settings).await?,
            None => DecisionsAhead::default(),
        };
        let board = Board::read(&head, req, &ahead, &mut report)?;

        let ranked: Option<Ranked> = match (&req.query, vectors) {
            (None, _) => None,
            (Some(BoardQuery::Keyword(text)), _) => Some(
                self.keyword(&head, &board, text, req.every_word, &mut report)
                    .await?,
            ),
            (Some(BoardQuery::Vector(text)), Some(vectors)) => Some(
                self.vector(&head, &board, vectors, text, &mut report, steps)
                    .await?,
            ),
            (Some(BoardQuery::Mixed { text, weights }), Some(vectors)) => {
                let keyword = self
                    .keyword(&head, &board, text, req.every_word, &mut report)
                    .await?;
                let vector = self
                    .vector(&head, &board, vectors, text, &mut report, steps)
                    .await?;
                Some(fuse(&board, keyword, vector, weights)?)
            }
            (Some(_), None) => return Err(WorkError::VectorSearchUnavailable),
        };

        let matched = matches(&board, ranked, &mut report);
        let total = matched.len();
        let end = page_end(req.limit, offset, total);
        let cards: Vec<CardHit> = matched
            .into_iter()
            .skip(offset)
            .take(end.saturating_sub(offset))
            .map(|(idx, score, reasons)| hit(&board.cards[idx], score, reasons))
            .collect();
        Ok(page_of(
            head.at(),
            cards,
            MatchCount::Exactly(total),
            end,
            report,
        ))
    }

    /// Keyword ranking: every corpus keyword hit in this board's scope at the
    /// pinned write, drained page by page, kept only where a sought word is in
    /// the text, and with `every_word` only on cards holding every part asked.
    async fn keyword(
        &self,
        head: &WorkHead,
        board: &Board,
        text: &str,
        every_word: bool,
        report: &mut BoardSearchReport,
    ) -> Result<Ranked, WorkError> {
        let asked = Asked::of(text);
        let sought = asked.sought(board);
        let found = self
            .keyword_drain(&sought, head.at(), KEYWORD_DRAIN_PAGE_ROWS, report)
            .await?;
        self.keyword_ranked(board, &found, &asked, &sought, every_word, report)
    }

    /// Every corpus keyword hit on `sought` in this board's scope at `at`,
    /// drained in pages of `page_rows`.
    async fn keyword_drain(
        &self,
        sought: &BTreeSet<String>,
        at: Snapshot,
        page_rows: NonZeroU32,
        report: &mut BoardSearchReport,
    ) -> Result<Vec<SearchHit>, WorkError> {
        // Words only, so no mark in the text is read as a qualified name and
        // narrowed away before the index sees it.
        let sent = sought
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        let mut found = Vec::new();
        let mut after = None;
        let mut followed = Followed::default();
        loop {
            let page = hylla_search::search(
                self.storage.as_ref(),
                keyword_drain_query(&sent, &self.scope, at, after, page_rows),
            )
            .await?;
            report.keyword_hits_read += page.items.len();
            found.extend(page.items);
            match followed.next(page.next_cursor) {
                NextRead::From(next) => after = Some(next),
                NextRead::Done => return Ok(found),
                NextRead::Repeats => return Err(WorkError::KeywordCursorRepeats),
            }
        }
    }

    /// `found` ranked on `board`: a hit counts only where a sought word is in
    /// the text, and with `every_word` only on cards holding every part asked.
    fn keyword_ranked(
        &self,
        board: &Board,
        found: &[SearchHit],
        asked: &Asked,
        sought: &BTreeSet<String>,
        every_word: bool,
        report: &mut BoardSearchReport,
    ) -> Result<Ranked, WorkError> {
        let mut ranked = Ranked::default();
        for found in found {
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

    async fn scan_meaning<'a>(
        &self,
        vectors: &'a BoardVectors,
        text: &str,
        k: NonZeroU32,
        rows: usize,
        steps: &SearchSteps,
    ) -> Result<Meaning<(&'a BoardVectors, Vec<SearchHit>)>, WorkError> {
        let query = steps
            .time(SearchStep::EmbedCall, vectors.embed_query(text))
            .await?;
        let scan_started = steps.start(SearchStep::VectorScan);
        let (scan_matches, hits) = if let Some(file) = &vectors.graph().file {
            let hits = file
                .board_vector_snapshot(
                    &self.scope,
                    &query,
                    k,
                    vectors.embedder().generation.as_deref(),
                )
                .await?;
            (hits.is_some(), hits.unwrap_or_default())
        } else {
            (
                true,
                hylla_search::vector_search(
                    vectors.graph().storage().as_ref(),
                    &query,
                    k,
                    Some(&self.scope),
                    VectorSearchMode::Exact,
                )
                .await?,
            )
        };
        steps.ended(SearchStep::VectorScan, scan_started);
        #[cfg(test)]
        if let Some(pause) = &self.after_vector_scan {
            pause.hits.set(hits.clone()).expect("one scan per fixture");
            pause.scanned.notify_one();
            pause.resume.notified().await;
        }
        if !scan_matches {
            return Ok(Meaning::Pending {
                comments: vectors.embeds_comments(),
            });
        }
        if let Some(file) = &vectors.graph().file {
            let state = file
                .board_embed_state(&self.scope, 0)
                .await
                .map_err(hylla_storage::StorageError::from)?;
            if let Some(stored) = state.generation.as_deref()
                && (!state.vectors_valid
                    || vectors.embedder().generation.as_deref() != Some(stored))
            {
                return Ok(Meaning::Pending {
                    comments: vectors.embeds_comments(),
                });
            }
        }
        Ok(Meaning::Ready((
            vectors,
            checked_scan(&self.artifact, hits, k, rows)?,
        )))
    }

    /// Vector ranking: embeds the query, then scores every vector in this
    /// board's scope exactly, through the corpus vector search. A kept piece
    /// with no vector is counted, never embedded here: in `not_embedded` when
    /// the model's cap refused it, otherwise in `not_embedded_yet`, whether it
    /// waits for the embed worker, is held by policy or failed.
    async fn vector(
        &self,
        head: &WorkHead,
        board: &Board,
        meaning: Meaning<&BoardVectors>,
        text: &str,
        report: &mut BoardSearchReport,
        steps: &SearchSteps,
    ) -> Result<Ranked, WorkError> {
        let scanned = match meaning {
            Meaning::Ready(vectors) => {
                // One slot beyond every open row makes a full scan distinguishable.
                let rows = head.row_count();
                let k = u32::try_from(rows.saturating_add(1))
                    .ok()
                    .and_then(NonZeroU32::new)
                    .ok_or(WorkError::BoardTooLargeForVectorScan { rows })?;
                self.scan_meaning(vectors, text, k, rows, steps).await?
            }
            Meaning::Pending { comments } => Meaning::Pending { comments },
        };
        let (vectors, hits) = match scanned {
            Meaning::Ready(pair) => pair,
            Meaning::Pending { comments } => {
                report.not_embedded_yet = board
                    .pieces
                    .values()
                    .filter(|piece| {
                        board.cards[piece.card].kept && piece.embedded(comments).is_some()
                    })
                    .count();
                return Ok(Ranked::default());
            }
        };

        let comments = vectors.embeds_comments();
        let mut ranked = Ranked::default();
        let mut embedded: HashSet<NodeId> = HashSet::new();
        for hit in hits {
            let found = Found {
                id: hit.id,
                score: hit.score,
            };
            let Some(piece) = board.pieces.get(&found.id) else {
                if head.row_of(&found.id).is_err() {
                    report.newer_than_view += 1;
                }
                continue;
            };
            // A piece that is not embedded never scores, even through a
            // vector stored for it while it was embedded.
            if piece.embedded(comments).is_none() {
                continue;
            }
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
        let mut refused: Vec<NodeId> = Vec::new();
        for (id, piece) in &board.pieces {
            if piece.embedded(comments).is_none()
                || !board.cards[piece.card].kept
                || embedded.contains(id)
            {
                continue;
            }
            if head.row_of(id)?.core.embedding_rejected {
                refused.push(id.clone());
            } else {
                report.not_embedded_yet += 1;
            }
        }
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
    let fused = fused_scores(board, &keyword, &vector, weights)?;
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

/// The fused score of each card either leg ranks, in no set order, as
/// [`fuse`] scores them: the reasons are not read.
fn fused_scores(
    board: &Board,
    keyword: &Ranked,
    vector: &Ranked,
    weights: &MixedWeights,
) -> Result<Normalized, WorkError> {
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
                staged(keyword),
                weights.relevance_half_saturation,
                weights.base_scale,
            ),
            weights.keyword,
        ),
        (
            Normalized::from_cosine(staged(vector), weights.base_scale),
            weights.vector,
        ),
    ];
    hylla_search::fuse(legs).ok_or(WorkError::NoWeightedSearchLeg)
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keyword_cursor_always_advances_and_one_that_repeats_ends_the_paging() {
        let c = |s: &str| Some(Cursor::new(s));
        // Each case: its name, the cursors the reads return, what each says.
        type Case = (&'static str, Vec<Option<Cursor>>, Vec<NextRead>);
        let cases: [Case; 5] = [
            ("one page", vec![None], vec![NextRead::Done]),
            (
                "pages that advance",
                vec![c("a"), c("b"), None],
                vec![
                    NextRead::From(Cursor::new("a")),
                    NextRead::From(Cursor::new("b")),
                    NextRead::Done,
                ],
            ),
            (
                "the cursor sent comes back",
                vec![c("a"), c("a")],
                vec![NextRead::From(Cursor::new("a")), NextRead::Repeats],
            ),
            (
                "a cycle to the first cursor",
                vec![c("a"), c("b"), c("a")],
                vec![
                    NextRead::From(Cursor::new("a")),
                    NextRead::From(Cursor::new("b")),
                    NextRead::Repeats,
                ],
            ),
            (
                "an empty cursor is a cursor",
                vec![c(""), c("")],
                vec![NextRead::From(Cursor::new("")), NextRead::Repeats],
            ),
        ];
        for (name, returned, wanted) in cases {
            let mut followed = Followed::default();
            let got: Vec<NextRead> = returned.into_iter().map(|n| followed.next(n)).collect();
            assert_eq!(got, wanted, "{name}");
        }
    }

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

    /// Each keyword page re-runs the whole match, so a 20-row default page
    /// makes the drain quadratic; the drain must ask for its wide page.
    #[test]
    fn the_keyword_drain_asks_for_its_wide_page_at_the_pinned_write() {
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
        let at = Snapshot::new(7);
        let query = keyword_drain_query("board", &scope, at, None, KEYWORD_DRAIN_PAGE_ROWS);
        assert_eq!(query.page_rows, Some(KEYWORD_DRAIN_PAGE_ROWS));
        assert!(
            KEYWORD_DRAIN_PAGE_ROWS.get() >= 1024,
            "the page must stay wide"
        );
        assert_eq!(query.snapshot, Some(SnapshotPredicate::At(at)));
        assert_eq!(query.scope, Some(scope));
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
                matched_facet: Some(hylla_model::EmbeddingFacet::Content),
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
        assert_eq!(
            parse_cursor(&cursor(at, 40)).expect("parses"),
            (at.value(), 40)
        );
        for bad in [
            "",
            "board-search:1",
            "board-search:x:1",
            "other:1:2",
            "board-search:1:2:3",
        ] {
            assert!(
                matches!(parse_cursor(bad), Err(WorkError::BadSearchCursor { .. })),
                "{bad:?}"
            );
        }
    }
}
