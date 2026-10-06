//! One search over the board: which cards, by column and by state, and which
//! of them match words, meaning, or both, answered by one call.
//!
//! The board is read at one pinned write ([`WorkGraph::head`]), so every
//! filter, every match and every page sees the same board.
//!
//! KEYWORD is the store's full-text index over every piece of card text: the
//! card's title and body, its comments, questions, answers and outcomes, and
//! the names of files attached to any of them. That index also holds each
//! row's stored metadata (author, ids), so a hit counts only when a query word
//! is in the text itself. A hit on metadata alone is counted in the report and
//! never returned.
//!
//! VECTOR ranks every card by its nearest piece of text. Before ranking it
//! embeds any piece not embedded yet, so a card written by any process, on any
//! path, is searchable on the next search with no hook on each write.
//!
//! MIXED fuses the two rankings by reciprocal rank: keyword relevance (bm25)
//! and cosine similarity are on scales that cannot be added, and a rank means
//! the same thing in both lists.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::{NonZeroU32, NonZeroUsize};

use hylla_llm::EmbedOutcome;
use hylla_model::{EmbeddingFacet, NodeId, SearchQuery, Snapshot, SnapshotPredicate};
use hylla_storage::{EmbeddingOutcome, EmbeddingWrite};
use serde::{Deserialize, Serialize};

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

/// What a search asks of the text, if anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardQuery {
    /// Full-text match on any word.
    Keyword(String),
    /// Nearest meaning, through board embeddings.
    Vector(String),
    /// Both, fused by reciprocal rank with the declared constant.
    Mixed {
        /// The query text.
        text: String,
        /// A card at rank `r` in one list scores `1 / (rrf_k + r)` from it.
        rrf_k: NonZeroU32,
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
    /// Both rankings, fused by reciprocal rank.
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

    /// The query this mode makes of `text`. `rrf_k` is the declared fusion
    /// constant, which only mixed reads; mixed with none declared is `None`.
    #[must_use]
    pub fn query(self, text: String, rrf_k: Option<NonZeroU32>) -> Option<BoardQuery> {
        match self {
            Self::Keyword => Some(BoardQuery::Keyword(text)),
            Self::Vector => Some(BoardQuery::Vector(text)),
            Self::Mixed => rrf_k.map(|rrf_k| BoardQuery::Mixed { text, rrf_k }),
        }
    }
}

/// One board search. Every filter is optional; omitted, it keeps every card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardSearch {
    /// Keep cards in any of these columns. A run's card is in the column its
    /// body holds.
    pub columns: Option<BTreeSet<String>>,
    /// Keep cards in any of these states.
    pub states: Option<BTreeSet<CardState>>,
    /// Rank the kept cards against this text; `None` keeps them all, in id
    /// order.
    pub query: Option<BoardQuery>,
    /// The most cards one page returns; `None` returns every match.
    pub limit: Option<NonZeroUsize>,
    /// The `next_cursor` of the page before.
    pub after: Option<String>,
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
}

const CURSOR_PREFIX: &str = "board-search";

fn cursor(at: Snapshot, offset: usize) -> String {
    format!("{CURSOR_PREFIX}:{}:{offset}", at.value())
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

/// The words of `text` as the match check compares them: maximal runs of
/// letters and digits, lowercased, accents folded as the full-text index
/// folds them.
fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase().chars().map(unaccent).collect())
        .collect()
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
    fn read(
        head: &WorkHead,
        req: &BoardSearch,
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
                (Some(column), _) => (CardKind::Board, Some(column.clone())),
                (None, true) => (CardKind::RunStep, Some(node.body.clone())),
                (None, false) => (CardKind::RunStep, None),
            };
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
                    waiting |= answers.is_empty();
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

            let mut states = vec![if node.archived {
                CardState::Archived
            } else {
                CardState::Active
            }];
            if waiting {
                states.push(CardState::Waiting);
            }
            states.sort();
            let kept = if req
                .columns
                .as_ref()
                .is_some_and(|keep| !column.as_ref().is_some_and(|c| keep.contains(c)))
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
            };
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
        let mut report = BoardSearchReport::default();
        let board = Board::read(&head, req, &mut report)?;

        let ranked: Option<Ranked> = match (&req.query, vectors) {
            (None, _) => None,
            (Some(BoardQuery::Keyword(text)), _) => {
                Some(self.keyword(&head, &board, text, &mut report).await?)
            }
            (Some(BoardQuery::Vector(text)), Some(vectors)) => Some(
                self.vector(&head, &board, vectors, text, &mut report)
                    .await?,
            ),
            (Some(BoardQuery::Mixed { text, rrf_k }), Some(vectors)) => {
                let keyword = self.keyword(&head, &board, text, &mut report).await?;
                let vector = self
                    .vector(&head, &board, vectors, text, &mut report)
                    .await?;
                Some(fuse(&board, &[keyword, vector], *rrf_k))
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

        let matched = hits.len();
        let end = req
            .limit
            .map_or(matched, |l| offset.saturating_add(l.get()).min(matched));
        let cards: Vec<CardHit> = hits
            .into_iter()
            .skip(offset)
            .take(end.saturating_sub(offset))
            .collect();
        let truncated = end < matched;
        Ok(BoardSearchPage {
            at: head.at(),
            cards,
            matched,
            truncated,
            next_cursor: truncated.then(|| cursor(head.at(), end)),
            report,
        })
    }

    /// Keyword ranking: every full-text hit at the pinned write, drained page
    /// by page, kept only where a query word is in the text.
    async fn keyword(
        &self,
        head: &WorkHead,
        board: &Board,
        text: &str,
        report: &mut BoardSearchReport,
    ) -> Result<Ranked, WorkError> {
        let asked = words(text);
        let mut ranked = Ranked::default();
        let mut after = None;
        loop {
            let page = self
                .storage
                .search(SearchQuery {
                    query: text.to_owned(),
                    scope: Some(self.scope.clone()),
                    snapshot: Some(SnapshotPredicate::At(head.at())),
                    after,
                    ..SearchQuery::default()
                })
                .await?;
            for found in page.items {
                let Some(piece) = board.pieces.get(&found.id) else {
                    continue;
                };
                if !board.cards[piece.card].kept {
                    continue;
                }
                let mut any = false;
                for (field, text) in &piece.fields {
                    let terms: Vec<String> = words(text).intersection(&asked).cloned().collect();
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
        Ok(ranked)
    }

    /// Vector ranking: embeds what is missing, then scores every vector in
    /// the board exactly.
    async fn vector(
        &self,
        head: &WorkHead,
        board: &Board,
        vectors: &BoardVectors,
        text: &str,
        report: &mut BoardSearchReport,
    ) -> Result<Ranked, WorkError> {
        let index = vectors
            .graph()
            .storage()
            .vector()
            .ok_or(WorkError::VectorIndexAbsent)?;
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
        let mut hits = index.top_k(&query, k, Some(&self.scope)).await?;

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
        if !missing.is_empty() {
            let texts: Vec<&str> = missing.iter().map(|(_, t)| *t).collect();
            let outcomes = vectors.embedder().embed(&texts).await?;
            let mut writes = Vec::with_capacity(outcomes.len());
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
                            EmbeddingOutcome::Embedded(v)
                        }
                        EmbedOutcome::TooLong { .. } => EmbeddingOutcome::RejectedOverCap,
                    },
                });
            }
            index.apply_embedding_outcomes(&self.scope, writes).await?;
            hits = index.top_k(&query, k, Some(&self.scope)).await?;
        }
        if hits.len() >= k.get() as usize {
            return Err(WorkError::BoardTooLargeForVectorScan { rows });
        }

        let mut ranked = Ranked::default();
        let mut embedded: HashSet<NodeId> = HashSet::new();
        for found in hits {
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
        Ok(ranked)
    }
}

/// Reciprocal-rank fusion: each list a card appears in adds `1 / (k + rank)`,
/// rank counted from 1, and the card keeps every list's reasons.
fn fuse(board: &Board, lists: &[Ranked], k: NonZeroU32) -> Ranked {
    let mut fused = Ranked::default();
    for list in lists {
        for (rank, card) in list.order(board).into_iter().enumerate() {
            let share = 1.0 / (f64::from(k.get()) + (rank + 1) as f64);
            let reasons = list.by_card[&card].1.clone();
            let entry = fused.by_card.entry(card).or_insert((0.0, Vec::new()));
            entry.0 += share;
            entry.1.extend(reasons);
        }
    }
    fused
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
