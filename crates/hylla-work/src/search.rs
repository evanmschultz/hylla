//! One search over the board: which cards, by column and by state, and which
//! of them match words, meaning, or both, answered by one call.
//!
//! The board is read at one pinned write ([`WorkGraph::head`]), so every
//! filter, every match and every page sees the same board.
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
//! number fits them all. Before ranking it embeds any piece not embedded yet,
//! so a card written by any process, on any path, is searchable on the next
//! search with no hook on each write.
//!
//! MIXED is the corpus fusion stage over both legs as above, the threshold
//! included: each card's best keyword and best vector score is put on the one
//! declared range, then averaged by the declared leg weights.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::{NonZeroU32, NonZeroUsize};

use hylla_llm::EmbedOutcome;
use hylla_model::{
    ArtifactRef, BaseScale, Cursor, EmbeddingFacet, MatchTier, NodeId, PositiveWeight, Scope,
    SearchHit, SearchQuery, Snapshot, SnapshotPredicate, UnitWeight, VectorSearchMode,
};
use hylla_search::Normalized;
use hylla_settings::SettingsDb;
use hylla_storage::{EmbeddingOutcome, EmbeddingWrite, WorkCardPlace};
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
    /// returned.
    pub metadata_only_hits: usize,
    /// Pieces of text this search embedded before ranking.
    pub embedded_now: usize,
    /// Pieces of text on kept cards with no vector because the model's
    /// declared input cap refuses them; vector search cannot reach them.
    pub not_embedded: Vec<NodeId>,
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
    /// search's own cost, counted so a change to it can be compared.
    #[serde(default)]
    pub board_rows_read: usize,
    /// Keyword index hits read, across every page drained.
    #[serde(default)]
    pub keyword_hits_read: usize,
<<<<<<< HEAD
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
||||||| 743f9b3c2
=======
    /// Commit completed after admission within the budget. The committed
    /// result remains authoritative; this is the overrun in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication_overrun_ms: Option<u128>,
>>>>>>> main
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

    pub(crate) fn end(self) -> std::time::Instant {
        self.end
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

    pub(crate) fn overrun_ms(self) -> Option<u128> {
        std::time::Instant::now()
            .checked_duration_since(self.end)
            .map(|d| d.as_millis())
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
const LISTING_PREFIX: &str = "board-listing";

/// Keyword hits read per index page. The drain reads every page, and each page
/// re-runs the whole match, so a small page makes the drain quadratic.
const KEYWORD_DRAIN_PAGE_ROWS: NonZeroU32 = NonZeroU32::new(4096).expect("4096 is not zero");

/// One page of the keyword drain, at the pinned write.
fn keyword_drain_query(
    sent: &str,
    scope: &Scope,
    at: Snapshot,
    after: Option<Cursor>,
) -> SearchQuery {
    SearchQuery {
        query: sent.to_owned(),
        scope: Some(scope.clone()),
        snapshot: Some(SnapshotPredicate::At(at)),
        after,
        page_rows: Some(KEYWORD_DRAIN_PAGE_ROWS),
        ..SearchQuery::default()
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
}

struct Board {
    cards: Vec<Card>,
    pieces: HashMap<NodeId, Piece>,
}

fn joined(title: Option<&str>, body: &str) -> String {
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
                    },
                    CardKind::RunStep => Piece {
                        card: idx,
                        fields: vec![(MatchField::StepKey, key.clone())],
                        embed: None,
                        vector_field: MatchField::StepKey,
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
    /// needs it not. A vector or mixed query first embeds every piece of board
    /// text that has no vector yet, through `vectors`.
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
<<<<<<< HEAD
        check_paging(req)?;
        let binding = Binding::of(req, &self.artifact, self.path.as_deref());
        let (given, pin) = match (&req.after, &req.listing) {
            (Some(raw), _) => (Some(raw), Some(parse_cursor(raw)?)),
            (None, Some(raw)) => (Some(raw), Some(parse_listing(raw, req.offset)?)),
            (None, None) => (None, None),
||||||| 743f9b3c2
        let offset = match &req.after {
            Some(raw) => Some(parse_cursor(raw)?),
            None => None,
=======
        self.search_board_before(req, vectors, settings, None).await
    }

    pub(crate) async fn search_board_before(
        &self,
        req: &BoardSearch,
        vectors: Option<&BoardVectors>,
        settings: Option<&SettingsDb>,
        deadline: Option<SearchDeadline>,
    ) -> Result<BoardSearchPage, WorkError> {
        let staged = self.stage_search_board(req, vectors, settings);
        let (mut page, writes) = match deadline {
            Some(deadline) => deadline.run(staged).await?,
            None => staged.await?,
        };
        if !writes.is_empty() {
            let vectors = vectors.ok_or(WorkError::VectorSearchUnavailable)?;
            // Never time out a blocking write by dropping its future. The
            // adapter checks expiry at lock acquisition, then owns completion.
            let saved = vectors.save(&self.scope, writes, deadline).await?;
            page.report.changed_while_embedding = saved.changed;
            page.report
                .changed_while_embedding
                .sort_by(|a, b| a.as_str().cmp(b.as_str()));
            if saved.saved {
                page.report.publication_overrun_ms = deadline.and_then(SearchDeadline::overrun_ms);
            }
        } else if let Some(deadline) = deadline
            && deadline.expired()
        {
            return Err(deadline.error());
        }
        Ok(page)
    }

    async fn stage_search_board(
        &self,
        req: &BoardSearch,
        vectors: Option<&BoardVectors>,
        settings: Option<&SettingsDb>,
    ) -> Result<(BoardSearchPage, Vec<EmbeddingWrite>), WorkError> {
        let mut writes = Vec::new();
        let offset = match &req.after {
            Some(raw) => Some(parse_cursor(raw)?),
            None => None,
>>>>>>> main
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
            return self
                .listing_range(req, settings, &binding, at, offset, high)
                .await;
        }
        let head = self.head_at(at).await?;
        let mut report = BoardSearchReport {
            board_rows_read: head.row_count() + head.edge_count(),
            ..BoardSearchReport::default()
        };
        let overlay = match settings {
            Some(settings) => DecisionsAhead::read(self, &head, settings).await?,
            None => DecisionsAhead::default(),
        };
        let board = Board::read(&head, req, &overlay, &mut report)?;

        let ranked: Option<Ranked> = match (&req.query, vectors) {
            (None, _) => None,
            (Some(BoardQuery::Keyword(text)), _) => Some(
                self.keyword(&head, &board, text, req.every_word, &mut report)
                    .await?,
            ),
            (Some(BoardQuery::Vector(text)), Some(vectors)) => Some(
                self.vector(&head, &board, vectors, text, &mut report, &mut writes)
                    .await?,
            ),
            (Some(BoardQuery::Mixed { text, weights }), Some(vectors)) => {
                let keyword = self
                    .keyword(&head, &board, text, req.every_word, &mut report)
                    .await?;
                let vector = self
                    .vector(&head, &board, vectors, text, &mut report, &mut writes)
                    .await?;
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
            Some(mut ranked) => {
                let order = ranked.order(&board);
                not_matched = board.cards.iter().filter(|c| c.kept).count() - order.len();
                order
                    .into_iter()
                    .map(|idx| {
                        let (score, mut reasons) = ranked
                            .by_card
                            .remove(&idx)
                            .unwrap_or((f64::NEG_INFINITY, Vec::new()));
                        reasons.sort_by(|a, b| {
                            b.score
                                .total_cmp(&a.score)
                                .then_with(|| a.node.as_str().cmp(b.node.as_str()))
                        });
                        hit(&board.cards[idx], Some(score), reasons)
                    })
                    .collect()
            }
        };
        report.not_matched = not_matched;
        report.board_nodes_decoded = usize::try_from(head.decode_count()).unwrap_or(usize::MAX);

        let positions = hits.len();
        // A token reads stored rows, so an answer showing a decision they do
        // not hold yet could only name a listing other than the one it shows.
        let listing = (req.query.is_none() && overlay.is_empty()).then(|| BoardListing {
            token: listing_token(head.at(), &binding),
            positions,
        });
        if req.count_only {
            let counts = count_rows(hits.iter().map(|hit| (hit.column.as_ref(), &hit.states)));
            return Ok(BoardSearchPage {
                at: head.at(),
                cards: Vec::new(),
                matched: positions,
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
        let cards = hits
            .into_iter()
            .skip(offset)
            .take(end.saturating_sub(offset))
            .collect();
<<<<<<< HEAD
        let truncated = end < positions;
        Ok(BoardSearchPage {
            at: head.at(),
            cards,
            matched: positions,
            truncated,
            next_cursor: truncated.then(|| cursor(head.at(), end, &binding)),
            report,
            listing,
            counts: None,
        })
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
||||||| 743f9b3c2
        let truncated = end < matched;
        Ok(BoardSearchPage {
            at: head.at(),
            cards,
            matched,
            truncated,
            next_cursor: truncated.then(|| cursor(head.at(), end)),
            report,
        })
=======
        let truncated = end < matched;
        Ok((
            BoardSearchPage {
                at: head.at(),
                cards,
                matched,
                truncated,
                next_cursor: truncated.then(|| cursor(head.at(), end)),
                report,
            },
            writes,
        ))
>>>>>>> main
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
        let mut ranked = Ranked::default();
        // Words only, so no mark in the text is read as a qualified name and
        // narrowed away before the index sees it.
        let sent = sought
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        let mut after = None;
        loop {
            let page = hylla_search::search(
                self.storage.as_ref(),
                keyword_drain_query(&sent, &self.scope, head.at(), after),
            )
            .await?;
            report.keyword_hits_read += page.items.len();
            for found in page.items {
                let Some(piece) = board.pieces.get(&found.id) else {
                    self.refuse_foreign(&found.id)?;
                    continue;
                };
                if !board.cards[piece.card].kept {
                    continue;
                }
                let mut any = false;
                for (field, text) in &piece.fields {
                    let terms: Vec<String> = words(text).intersection(&sought).cloned().collect();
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
                            score: f64::from(found.score),
                            terms,
                        },
                    );
                }
                if !any {
                    report.metadata_only_hits += 1;
                }
            }
            match page.next_cursor {
                Some(next) => after = Some(next),
                None => break,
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

    /// Vector ranking: embeds what is missing, then scores every vector in
    /// this board's scope exactly, through the corpus vector search.
    async fn vector(
        &self,
        head: &WorkHead,
        board: &Board,
        vectors: &BoardVectors,
        text: &str,
        report: &mut BoardSearchReport,
        writes: &mut Vec<EmbeddingWrite>,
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

        let have: HashSet<&NodeId> = hits.iter().map(|h| &h.id).collect();
        let mut missing: Vec<(&NodeId, &str)> = Vec::new();
        for (id, piece) in &board.pieces {
            let Some(text) = piece.embed.as_deref() else {
                continue;
            };
            if have.contains(id) || head.row_of(id)?.core.embedding_rejected {
                continue;
            }
            missing.push((id, text));
        }
        missing.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        let mut scored: Vec<(NodeId, f32)> = hits.into_iter().map(|h| (h.id, h.score)).collect();
        if !missing.is_empty() {
            let texts: Vec<&str> = missing.iter().map(|(_, t)| *t).collect();
            let outcomes = vectors.embedder().embed(&texts).await?;
            writes.reserve(outcomes.len());
            let mut in_hand: Vec<(NodeId, f32)> = Vec::new();
            for ((id, _), outcome) in missing.iter().zip(outcomes) {
                let row = head.row_of(id)?;
                writes.push(EmbeddingWrite {
                    node_id: (*id).clone(),
                    facet: EmbeddingFacet::Content,
                    expected_version_start: row.version.version_start,
                    expected_content_fingerprint: row.core.content_fingerprint(),
                    outcome: match outcome {
                        EmbedOutcome::Embedded(v) => {
                            report.embedded_now += 1;
                            // Scored by the index's own formula, so the
                            // score is the one the scan gives once saved.
                            let score = hylla_storage_sqlite::vector_score(&query, &v)
                                .map_err(|e| WorkError::Storage(e.into()))?;
                            in_hand.push(((*id).clone(), score));
                            EmbeddingOutcome::Embedded(v)
                        }
                        EmbedOutcome::TooLong { .. } => EmbeddingOutcome::RejectedOverCap,
                    },
                });
            }
            // Rank the pinned text before publication. A later concurrent
            // edit must not replace this search's score with its new vector.
            scored.extend(in_hand);
        }

        let mut ranked = Ranked::default();
        let mut embedded: HashSet<NodeId> = HashSet::new();
        for (id, score) in scored {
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
        let query = keyword_drain_query("board", &scope, at, None);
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
