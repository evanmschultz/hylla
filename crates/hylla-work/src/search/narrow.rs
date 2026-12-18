//! A board search read from what its answer names alone, so its cost follows
//! its hits and its page, not the board. A search by meaning walks every
//! card's thread by its edges as well ([`vector`]), and pays for the exact
//! vector scan, which reads every vector in the board's scope.
//!
//! Where every card sits decides every filter and every count
//! ([`hylla_storage::Storage::work_card_places`]): one statement over the
//! card rows, mapping no text and walking no thread. The keyword index names the rows that match; the edges from each
//! hit to its card say which card's text it is, and only a hit on a card the
//! filters keep has its row read. A query of one word typed in part stands for
//! the words on the board it begins, so the rows whose words begin with it are
//! read too ([`hylla_storage::Storage::keyword_prefix_ids`]). The cards the
//! page returns are read last, for their titles and their questions.
//!
//! A page of a keyword search, and of a mixed search that needs not every
//! word, reads its keyword hits best first and stops once the page is sure
//! ([`walk`]). Where the store cannot read so,
//! a page of a keyword search, and the keyword part of a mixed search, read
//! no hit's row to rank when the file's index lists its words (Compact). The
//! list says which words a beginning stands for and which row holds each word
//! in which column. The edges say whose card, and the index scores each hit.
//! Only the rows of the page's cards' hits are read, for their reasons
//! ([`hylla_storage::Storage::keyword_terms_at`]). So a long sentence whose
//! words most cards hold reads the rows of one page, not of nearly every card.
//!
//! Each piece is built as the whole board read builds it ([`Board::read`]),
//! so both reads give the same answer; `search_board_whole_read` holds them
//! to that.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;

use futures::TryStreamExt;
use futures::future::Either;
use hylla_model::{Edge, Node, NodeId, NodeQuery, SearchHit, Snapshot, SnapshotPredicate};
use hylla_settings::SettingsDb;
use hylla_storage::StorageError;

use super::steps::{Part, SearchStep, SearchSteps};
use super::{
    Asked, Board, BoardQuery, BoardSearch, BoardSearchPage, BoardSearchReport, Card, CardKind,
    CardState, KEYWORD_ONE_PAGE_ROWS, MatchCount, MatchField, MatchReason, Piece, best_first, fuse,
    hit, kept_by, matches, page_end, page_of, text_piece,
};
use crate::embed::BoardVectors;
use crate::settings_request::DecisionsAhead;
use crate::{WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};

mod vector;
mod walk;

/// One page of cards, each with its score and reasons, out of how many
/// matched, and where the page ends.
type Paged = (
    Vec<(usize, Option<f64>, Vec<MatchReason>)>,
    MatchCount,
    usize,
);

/// The longest way from a piece to its card: a file on an answer, the
/// answer's question, the question's card.
const THREAD_HOPS: usize = 3;

/// The edges a piece of card text hangs on its card by.
const THREAD_EDGES: [WorkEdgeKind; 3] = [
    WorkEdgeKind::On,
    WorkEdgeKind::Answers,
    WorkEdgeKind::AttachedTo,
];

/// Whether `id` is a row of a card's thread that is not the card itself: the
/// rows whose edges [`WorkGraph::locate`] walks to find their card.
fn leads_to_card(id: &NodeId) -> bool {
    matches!(
        WorkNodeKind::of_id(id),
        Some(
            WorkNodeKind::Comment
                | WorkNodeKind::Outcome
                | WorkNodeKind::Question
                | WorkNodeKind::Answer
                | WorkNodeKind::Attachment
        )
    )
}

/// Whether the index column a word is in (`in_key`) is the text a piece in
/// `role` on `card` is read as: a run step's own row is read as its key, and
/// every other piece as its text, so a board card's key is no field of it.
fn read_as(card: &Card, role: Role, in_key: bool) -> bool {
    in_key == (matches!(role, Role::Own) && card.kind == CardKind::RunStep)
}

/// Whether row `id` holds a word, in the index column `in_key` names, in the
/// text its piece is read as, on a card this reader may read.
fn in_field(
    cards: &[Card],
    placed: &HashMap<NodeId, (usize, Role)>,
    id: &NodeId,
    in_key: bool,
) -> bool {
    placed
        .get(id)
        .is_some_and(|(card, role)| read_as(&cards[*card], *role, in_key))
}

/// How a piece hangs on its card, which says the field it is read as.
#[derive(Clone, Copy)]
enum Role {
    /// The card's own row.
    Own,
    /// A comment, outcome or question `on` the card.
    On,
    /// An answer to a question on the card.
    Answer,
    /// A file attached to the card or to a row of its thread.
    File,
}

/// The keyword part ranked from the index's list of its words: each kept
/// card's score, and what [`WorkGraph::listed_reasons`] needs to read the
/// reasons of the cards a page shows.
struct Listed {
    asked: Asked,
    sought: BTreeSet<String>,
    found: Vec<SearchHit>,
    placed: HashMap<NodeId, (usize, Role)>,
    scores: BTreeMap<usize, f64>,
}

impl Listed {
    /// The scores as a part's ranks, with no reason yet.
    fn ranked(&self) -> super::Ranked {
        let mut ranked = super::Ranked::default();
        for (card, score) in &self.scores {
            ranked.by_card.insert(*card, (*score, Vec::new()));
        }
        ranked
    }
}

/// The keyword part of a mixed search: ranked from the index's list of its
/// words, its reasons read for the page alone, or ranked from every hit's row;
/// or, for a page, begun as a walk of its hits best first that fusion reads on.
enum KeywordPart {
    Listed(Listed),
    Read(super::Ranked),
    Walked(Box<walk::Walk>),
}

/// What one narrow search has read, so far.
struct Narrow<'a> {
    req: &'a BoardSearch,
    at: Snapshot,
    board: Board,
    /// Each card's place in `board.cards`.
    index: HashMap<NodeId, usize>,
    /// Card rows read, for a returned card's title.
    cards_read: HashMap<NodeId, WorkNode>,
    /// Node and edge rows read.
    rows_read: usize,
}

impl Narrow<'_> {
    /// What the meaning part reads of this search, copied out so the keyword
    /// part may write the rest while the meaning part runs.
    fn sight(&self) -> vector::Sight {
        vector::Sight::of(self.at, &self.board.cards)
    }

    /// Takes in what the meaning part read: its rows and its counts.
    fn take_meaning(
        &mut self,
        meant: vector::MeaningRead,
        report: &mut BoardSearchReport,
    ) -> super::Ranked {
        self.rows_read += meant.rows;
        // Every field named, so a field added to the report is handled here
        // before this builds.
        let BoardSearchReport {
            on_board,
            not_in_columns,
            not_in_states,
            not_matched,
            metadata_only_hits,
            embedded_now,
            not_embedded,
            not_embedded_yet,
            newer_than_view,
            changed_while_embedding,
            below_threshold,
            board_rows_read,
            keyword_hits_read,
            narrow_fell_back,
            publication_overrun_ms,
        } = meant.report;
        debug_assert!(
            on_board == 0
                && not_in_columns == 0
                && not_in_states == 0
                && not_matched == 0
                && metadata_only_hits == 0
                && embedded_now == 0
                && changed_while_embedding.is_empty()
                && board_rows_read == 0
                && keyword_hits_read == 0
                && !narrow_fell_back
                && publication_overrun_ms.is_none(),
            "the meaning part counts only what it is taken in for"
        );
        report.not_embedded = not_embedded;
        report.not_embedded_yet += not_embedded_yet;
        report.newer_than_view += newer_than_view;
        report.below_threshold += below_threshold;
        meant.ranked
    }
}

/// Runs the keyword part and the meaning part side by side. A failure surfaces
/// as it would were the keyword part run first: the keyword part's failure is
/// returned at once, and the meaning part's waits for the keyword part to end,
/// whose own failure comes first.
async fn side_by_side<K, M>(
    keyword: impl Future<Output = Result<K, WorkError>>,
    meaning: impl Future<Output = Result<M, WorkError>>,
) -> Result<(K, M), WorkError> {
    let keyword = std::pin::pin!(keyword);
    let meaning = std::pin::pin!(meaning);
    match futures::future::select(keyword, meaning).await {
        Either::Left((keyword, meaning)) => {
            let keyword = keyword?;
            Ok((keyword, meaning.await?))
        }
        Either::Right((meaning, keyword)) => {
            let keyword = keyword.await?;
            Ok((keyword, meaning?))
        }
    }
}

impl WorkGraph {
    /// A search with no query, or with `query`, answered exactly as the whole
    /// board read answers it, from the rows it names alone.
    pub(super) async fn stage_narrow(
        &self,
        req: &BoardSearch,
        query: Option<&BoardQuery>,
        vectors: Option<super::Meaning<&BoardVectors>>,
        settings: Option<&SettingsDb>,
        after: Option<(i64, usize)>,
        steps: &SearchSteps,
    ) -> Result<BoardSearchPage, WorkError> {
        let narrow_started = steps.start(SearchStep::NarrowRead);
        // The latest write is the pin of every read below, and the mark a
        // cursor carries, so a board changed since refuses it.
        let at = self.high_water().await?;
        let offset = match after {
            Some((cursor_at, _)) if cursor_at != at.value() => {
                return Err(WorkError::SearchCursorStale {
                    cursor_at,
                    board_at: at.value(),
                });
            }
            Some((_, offset)) => offset,
            None => 0,
        };
        let mut rows_read = 0;
        let ahead = match settings {
            Some(settings) => {
                // The decisions read their own requests at the pin.
                let pin = self.recipient_items_head_at(Vec::new(), at).await?;
                rows_read += pin.rows_read();
                DecisionsAhead::read(self, &pin, settings).await?
            }
            None => DecisionsAhead::default(),
        };
        // Waiting decides a card's place in the filters only when they name it.
        let waiting = match &req.states {
            Some(keep) if keep.contains(&CardState::Waiting) => {
                Some(self.waiting_cards_at(at, &ahead, &mut rows_read).await?)
            }
            _ => None,
        };
        let mut report = BoardSearchReport::default();
        let mut narrow = Narrow {
            req,
            at,
            board: Board {
                cards: Vec::new(),
                pieces: HashMap::new(),
            },
            index: HashMap::new(),
            cards_read: HashMap::new(),
            rows_read,
        };
        self.read_cards(&mut narrow, &ahead, waiting.as_ref(), &mut report)
            .await?;
        if !narrow.req.withheld.is_empty() {
            // The counts take in rows on withheld cards, which the reply keeps
            // from its reader.
            steps.withhold_rows();
        }
        steps.read(Part::Narrow, narrow.rows_read);
        steps.ended(SearchStep::NarrowRead, narrow_started);
        // A page of a keyword search reads its hits best first and stops once
        // the page is sure; where the store cannot read so, it is read from
        // the index where the file lists its words; any other search reads
        // each hit's row.
        let listed = match (query, req.limit) {
            (Some(BoardQuery::Keyword(text)), Some(limit)) => {
                let started = steps.start(SearchStep::KeywordPart);
                let before = narrow.rows_read;
                let mut listed = self
                    .walked_keyword_page(&mut narrow, text, offset, limit, &mut report)
                    .await?;
                if listed.is_none() {
                    listed = self
                        .listed_keyword_page(&mut narrow, text, offset, &mut report)
                        .await?;
                }
                if listed.is_some() {
                    steps.read(Part::Keyword, narrow.rows_read - before);
                    steps.read(Part::KeywordHits, report.keyword_hits_read);
                    steps.ended(SearchStep::KeywordPart, started);
                }
                listed
            }
            _ => None,
        };
        let (page, total, end) = match listed {
            Some(paged) => paged,
            None => match (query, vectors) {
                (None, _) => {
                    self.ranked_page(&mut narrow, None, None, offset, &mut report, steps)
                        .await?
                }
                (Some(BoardQuery::Keyword(text)), _) => {
                    let ranked = self
                        .timed_keyword(&mut narrow, text, &mut report, steps)
                        .await?;
                    self.ranked_page(&mut narrow, Some(ranked), None, offset, &mut report, steps)
                        .await?
                }
                (Some(BoardQuery::Vector(text)), Some(vectors)) => {
                    let sight = narrow.sight();
                    let meant = self.narrow_vector(&sight, vectors, text, steps).await?;
                    let ranked = narrow.take_meaning(meant, &mut report);
                    self.ranked_page(&mut narrow, Some(ranked), None, offset, &mut report, steps)
                        .await?
                }
                (Some(BoardQuery::Mixed { text, weights }), Some(vectors)) => {
                    self.mixed_page(
                        &mut narrow,
                        text,
                        weights,
                        vectors,
                        offset,
                        &mut report,
                        steps,
                    )
                    .await?
                }
                (Some(_), None) => return Err(WorkError::VectorSearchUnavailable),
            },
        };
        let shown: Vec<usize> = page.iter().map(|(idx, _, _)| *idx).collect();
        let started = steps.start(SearchStep::PageRead);
        let before = narrow.rows_read;
        self.read_shown(&mut narrow, &shown, waiting.is_none(), &ahead)
            .await?;
        steps.read(Part::Page, narrow.rows_read - before);
        steps.read(Part::KeywordHits, report.keyword_hits_read);
        steps.ended(SearchStep::PageRead, started);
        report.board_rows_read = narrow.rows_read;
        let cards = page
            .into_iter()
            .map(|(idx, score, reasons)| hit(&narrow.board.cards[idx], score, reasons))
            .collect();
        Ok(page_of(at, cards, total, end, report))
    }

    /// One page of every card `ranked` holds, best first, or of every kept
    /// card with no query, out of an exact count. `reasons_left` adds the
    /// keyword reasons the index's word list left for the page's cards.
    async fn ranked_page(
        &self,
        narrow: &mut Narrow<'_>,
        ranked: Option<super::Ranked>,
        reasons_left: Option<&Listed>,
        offset: usize,
        report: &mut BoardSearchReport,
        steps: &SearchSteps,
    ) -> Result<Paged, WorkError> {
        let matched = matches(&narrow.board, ranked, report);
        let total = matched.len();
        let end = page_end(narrow.req.limit, offset, total);
        let mut page: Vec<_> = matched
            .into_iter()
            .skip(offset)
            .take(end.saturating_sub(offset))
            .collect();
        if let Some(listed) = reasons_left {
            // The keyword part's rows and time, counted with the rest of it.
            let started = steps.start(SearchStep::KeywordPart);
            let before = narrow.rows_read;
            self.listed_reasons(narrow, listed, &mut page).await?;
            steps.add(Part::Keyword, narrow.rows_read - before);
            steps.extend(SearchStep::KeywordPart, started);
        }
        Ok((page, MatchCount::Exactly(total), end))
    }

    /// One page of a mixed search: the keyword part and the meaning part side
    /// by side, then fused. The meaning part reads none of what the keyword
    /// part writes, so neither waits on the other. A page that needs not
    /// every word, from a store that scores a few rows alone, walks the
    /// keyword hits best first and stops once fusion can no longer change it
    /// ([`Self::walked_mixed_page`]); its further keyword reads are timed
    /// with the fusion.
    #[allow(clippy::too_many_arguments)]
    async fn mixed_page(
        &self,
        narrow: &mut Narrow<'_>,
        text: &str,
        weights: &super::MixedWeights,
        vectors: super::Meaning<&BoardVectors>,
        offset: usize,
        report: &mut BoardSearchReport,
        steps: &SearchSteps,
    ) -> Result<Paged, WorkError> {
        // With every word, a card waits on its whole thread to match, and a
        // page reads nearly every hit: the whole read costs less.
        let end = narrow
            .req
            .limit
            .filter(|_| !narrow.req.every_word)
            .map(|limit| offset.saturating_add(limit.get()));
        let sight = narrow.sight();
        let (keyword, meant) = side_by_side(
            self.timed_mixed_keyword(narrow, text, end, report, steps),
            self.narrow_vector(&sight, vectors, text, steps),
        )
        .await?;
        let vector = narrow.take_meaning(meant, report);
        let started = steps.start(SearchStep::Fuse);
        let (keyword, reasons_left) = match keyword {
            KeywordPart::Walked(walk) => {
                let before = narrow.rows_read;
                let paged = self
                    .walked_mixed_page(narrow, *walk, vector, weights, offset, report)
                    .await?;
                steps.add(Part::Keyword, narrow.rows_read - before);
                steps.read(Part::KeywordHits, report.keyword_hits_read);
                steps.ended(SearchStep::Fuse, started);
                return Ok(paged);
            }
            KeywordPart::Listed(listed) => (listed.ranked(), Some(listed)),
            KeywordPart::Read(ranked) => (ranked, None),
        };
        let fused = fuse(&narrow.board, keyword, vector, weights)?;
        steps.ended(SearchStep::Fuse, started);
        self.ranked_page(
            narrow,
            Some(fused),
            reasons_left.as_ref(),
            offset,
            report,
            steps,
        )
        .await
    }

    /// Every card at the pin from where it sits, in id order, with every
    /// decision in `ahead` laid over it and every filter and count decided,
    /// as [`Board::read`] decides them. A title is read only for a card the
    /// page returns ([`Self::read_shown`]).
    async fn read_cards(
        &self,
        narrow: &mut Narrow<'_>,
        ahead: &DecisionsAhead,
        waiting: Option<&HashSet<NodeId>>,
        report: &mut BoardSearchReport,
    ) -> Result<(), WorkError> {
        let mut facts = self
            .storage
            .work_card_places(&self.scope, narrow.at)
            .await
            .map_err(|error| match error {
                StorageError::WorkNodeCorrupt { id, reason } => WorkError::Corrupt { id, reason },
                error => WorkError::Storage(error),
            })?;
        narrow.rows_read += facts.len();
        // The id order every board read gives, whatever order the store keeps.
        facts.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        for fact in facts {
            let (kind, column) = match &fact.column {
                Some(column) => (
                    CardKind::Board,
                    ahead.column_of(&fact.id, Some(column)).map(str::to_owned),
                ),
                None => (CardKind::RunStep, fact.step_column.clone()),
            };
            if column
                .as_ref()
                .is_some_and(|c| narrow.req.withheld.contains(c))
            {
                continue;
            }
            let mut states = vec![if fact.archived {
                CardState::Archived
            } else {
                CardState::Active
            }];
            if waiting.is_some_and(|w| w.contains(&fact.id)) {
                states.push(CardState::Waiting);
            }
            states.sort();
            let kept = kept_by(narrow.req, column.as_ref(), &states, report);
            narrow
                .index
                .insert(fact.id.clone(), narrow.board.cards.len());
            narrow.board.cards.push(Card {
                id: fact.id,
                key: fact.key,
                kind,
                title: None,
                column,
                states,
                kept,
            });
        }
        report.on_board = narrow.board.cards.len();
        Ok(())
    }

    /// [`Self::narrow_keyword`], its time and the rows it read recorded in
    /// `steps`.
    async fn timed_keyword(
        &self,
        narrow: &mut Narrow<'_>,
        text: &str,
        report: &mut BoardSearchReport,
        steps: &SearchSteps,
    ) -> Result<super::Ranked, WorkError> {
        let started = steps.start(SearchStep::KeywordPart);
        let before = narrow.rows_read;
        let ranked = self.narrow_keyword(narrow, text, report).await?;
        steps.read(Part::Keyword, narrow.rows_read - before);
        steps.read(Part::KeywordHits, report.keyword_hits_read);
        steps.ended(SearchStep::KeywordPart, started);
        Ok(ranked)
    }

    /// The keyword part of a mixed search: for a page that ends at `end`,
    /// begun as a walk of its hits best first where the store scores a few
    /// rows alone; else from the index's list of its words where the file
    /// keeps one ([`Self::listed_keyword`]), from every hit's row where it
    /// does not. Its time and the rows it read are recorded in `steps`.
    ///
    /// From the list, it carries the list's gap that [`Self::listed_keyword`]
    /// names. Card edge-compact-keyword-word-list-folding-2026-11-13.
    async fn timed_mixed_keyword(
        &self,
        narrow: &mut Narrow<'_>,
        text: &str,
        end: Option<usize>,
        report: &mut BoardSearchReport,
        steps: &SearchSteps,
    ) -> Result<KeywordPart, WorkError> {
        let started = steps.start(SearchStep::KeywordPart);
        let before = narrow.rows_read;
        if let Some(end) = end
            && self.walkable(narrow).await?
        {
            let counted = report.clone();
            let mut walk = self.walk_start(narrow, text, end).await?;
            self.list_hits(narrow, &mut walk, report).await?;
            if walk.stuck {
                // The store named a page of hits it returned already: the
                // walk cannot answer, so the part is read as a whole list is.
                *report = counted;
                report.narrow_fell_back = true;
            } else {
                self.read_more(narrow, &mut walk, report).await?;
                steps.read(Part::Keyword, narrow.rows_read - before);
                steps.read(Part::KeywordHits, report.keyword_hits_read);
                steps.ended(SearchStep::KeywordPart, started);
                return Ok(KeywordPart::Walked(Box::new(walk)));
            }
        }
        if let Some(listed) = self.listed_keyword(narrow, text, report).await? {
            steps.read(Part::Keyword, narrow.rows_read - before);
            steps.read(Part::KeywordHits, report.keyword_hits_read);
            steps.ended(SearchStep::KeywordPart, started);
            return Ok(KeywordPart::Listed(listed));
        }
        Ok(KeywordPart::Read(
            self.timed_keyword(narrow, text, report, steps).await?,
        ))
    }

    /// Keyword ranking over the pieces the index names, as
    /// [`WorkGraph::keyword`] ranks the whole board's.
    async fn narrow_keyword(
        &self,
        narrow: &mut Narrow<'_>,
        text: &str,
        report: &mut BoardSearchReport,
    ) -> Result<super::Ranked, WorkError> {
        let asked = Asked::of(text);
        if let Some(prefix) = &asked.prefix {
            // Every row that can hold a word the last word begins, on any card
            // this reader may read, kept or not: those words are what it
            // stands for.
            let candidates = self
                .storage
                .keyword_prefix_ids(&self.scope, prefix, narrow.at)
                .await?;
            self.read_pieces(narrow, &candidates, true).await?;
        }
        let sought = asked.sought(&narrow.board);
        let found = self
            .keyword_drain(&sought, narrow.at, KEYWORD_ONE_PAGE_ROWS, report)
            .await?;
        let mut new: Vec<NodeId> = found
            .iter()
            .filter(|hit| !narrow.board.pieces.contains_key(&hit.id))
            .map(|hit| hit.id.clone())
            .collect();
        new.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        new.dedup();
        self.read_pieces(narrow, &new, false).await?;
        self.keyword_ranked(
            &narrow.board,
            &found,
            &asked,
            &sought,
            narrow.req.every_word,
            report,
        )
    }

    /// One page of a keyword search answered as [`Self::narrow_keyword`] and
    /// [`matches()`] answer it, from [`Self::listed_keyword`]: only the rows
    /// of the page's cards are read, for its titles and its reasons. `None`
    /// where the index lists no words, before anything is read or counted.
    async fn listed_keyword_page(
        &self,
        narrow: &mut Narrow<'_>,
        text: &str,
        offset: usize,
        report: &mut BoardSearchReport,
    ) -> Result<Option<Paged>, WorkError> {
        let Some(listed) = self.listed_keyword(narrow, text, report).await? else {
            return Ok(None);
        };
        let cards = &narrow.board.cards;
        let mut order: Vec<usize> = listed.scores.keys().copied().collect();
        order.sort_by(|a, b| {
            listed.scores[b]
                .total_cmp(&listed.scores[a])
                .then_with(|| cards[*a].id.as_str().cmp(cards[*b].id.as_str()))
        });
        report.not_matched = cards.iter().filter(|c| c.kept).count() - order.len();
        let total = order.len();
        let end = page_end(narrow.req.limit, offset, total);
        let shown: Vec<usize> = order
            .into_iter()
            .skip(offset)
            .take(end.saturating_sub(offset))
            .collect();
        let mut page: Vec<_> = shown
            .into_iter()
            .map(|idx| (idx, Some(listed.scores[&idx]), Vec::new()))
            .collect();
        self.listed_reasons(narrow, &listed, &mut page).await?;
        Ok(Some((page, MatchCount::Exactly(total), end)))
    }

    /// The keyword part ranked as [`Self::narrow_keyword`] ranks it, from the
    /// index's list of its words ([`hylla_storage::Storage::keyword_terms_at`])
    /// and the edges: which words the last word stands for, which cards match,
    /// each card's score and every count, with no hit's row read. The reasons
    /// are left for the cards a page shows ([`Self::listed_reasons`]), so the
    /// rows read follow the page, not the hits.
    ///
    /// The list holds a word as the index folds it, and the whole board read
    /// reads it as [`super::words`] folds it. Both remove accents alike, by
    /// the index's own table. A query word outside ASCII is `None` here, and
    /// the rows are read. A row's word that the index lowercases or splits
    /// otherwise than `words` does (`ſ` to `s`, a final `ς` to `σ`, a
    /// circled letter or a Devanagari vowel sign split off) can still change
    /// what the last word stands for, a reason's words or whether a hit is
    /// counted as metadata alone. Card
    /// edge-compact-keyword-word-list-folding-2026-11-13.
    ///
    /// `None` also when the file keeps no word list, before anything is read
    /// or counted, so the caller reads the rows instead.
    async fn listed_keyword(
        &self,
        narrow: &mut Narrow<'_>,
        text: &str,
        report: &mut BoardSearchReport,
    ) -> Result<Option<Listed>, WorkError> {
        let asked = Asked::of(text);
        if !asked
            .whole
            .iter()
            .chain(&asked.prefix)
            .all(|w| w.is_ascii())
        {
            return Ok(None);
        }
        let whole: Vec<String> = asked.whole.iter().cloned().collect();
        let listed = match self
            .storage
            .keyword_terms_at(&self.scope, &whole, asked.prefix.as_deref(), narrow.at)
            .await
        {
            Ok(Some(listed)) => listed,
            Ok(None) | Err(StorageError::WorkBoardReadUnsupported) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        // Each row holding a word asked, on a card this reader may read: a
        // withheld card's rows are on none, so its words stand for nothing.
        let mut ids: Vec<NodeId> = listed.iter().map(|term| term.id.clone()).collect();
        ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        ids.dedup();
        let mut placed: HashMap<NodeId, (usize, Role)> =
            self.locate(narrow, &ids).await?.into_iter().collect();
        let mut sought = asked.whole.clone();
        if let Some(prefix) = &asked.prefix {
            sought.insert(prefix.clone());
            for term in &listed {
                if term.term.starts_with(prefix.as_str())
                    && in_field(&narrow.board.cards, &placed, &term.id, term.in_key)
                {
                    sought.insert(term.term.clone());
                }
            }
        }
        let found = self
            .keyword_drain(&sought, narrow.at, KEYWORD_ONE_PAGE_ROWS, report)
            .await?;
        let mut new: Vec<NodeId> = found
            .iter()
            .filter(|hit| !placed.contains_key(&hit.id))
            .map(|hit| hit.id.clone())
            .collect();
        new.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        new.dedup();
        placed.extend(self.locate(narrow, &new).await?);
        // The words sought that each row holds in the text it is read as.
        let mut held_by_row: HashMap<&NodeId, BTreeSet<&str>> = HashMap::new();
        for term in &listed {
            if sought.contains(&term.term)
                && in_field(&narrow.board.cards, &placed, &term.id, term.in_key)
            {
                held_by_row
                    .entry(&term.id)
                    .or_default()
                    .insert(term.term.as_str());
            }
        }
        // Each kept card's best score and every word it holds, as
        // `keyword_ranked` finds them. No row of card text the index holds is
        // a board-change line, so none hides a name and every score is the
        // index's.
        let mut by_card: BTreeMap<usize, (f64, BTreeSet<&str>)> = BTreeMap::new();
        for hit in &found {
            let Some((card, _)) = placed.get(&hit.id) else {
                self.refuse_foreign(&hit.id)?;
                continue;
            };
            if !narrow.board.cards[*card].kept {
                continue;
            }
            let Some(held) = held_by_row.get(&hit.id) else {
                report.metadata_only_hits += 1;
                continue;
            };
            let entry = by_card
                .entry(*card)
                .or_insert((f64::NEG_INFINITY, BTreeSet::new()));
            entry.0 = entry.0.max(f64::from(hit.score));
            entry.1.extend(held.iter().copied());
        }
        if narrow.req.every_word {
            by_card.retain(|_, (_, held)| asked.all_held(held));
        }
        let scores = by_card
            .into_iter()
            .map(|(card, (score, _))| (card, score))
            .collect();
        Ok(Some(Listed {
            asked,
            sought,
            found,
            placed,
            scores,
        }))
    }

    /// Adds to each card of `page` that the keyword part ranks the keyword
    /// reasons [`Self::listed_keyword`] left out, ahead of any reason it holds
    /// already, and sorts them best
    /// first, as [`fuse`] and [`matches()`] order a card's reasons. Only the
    /// rows of the page's cards' hits are read.
    async fn listed_reasons(
        &self,
        narrow: &mut Narrow<'_>,
        listed: &Listed,
        page: &mut [(usize, Option<f64>, Vec<MatchReason>)],
    ) -> Result<(), WorkError> {
        // A card the keyword part left out, by `every_word`, holds no keyword
        // reason, though the meaning part may still bring it to the page.
        let on_page: HashSet<usize> = page
            .iter()
            .map(|(idx, _, _)| *idx)
            .filter(|idx| listed.scores.contains_key(idx))
            .collect();
        let mut ranked = self
            .page_reasons(
                narrow,
                &listed.found,
                &listed.placed,
                &on_page,
                &listed.asked,
                &listed.sought,
            )
            .await?;
        for (idx, _, reasons) in page {
            if let Some((_, mut keyword)) = ranked.by_card.remove(idx) {
                keyword.append(reasons);
                *reasons = keyword;
            }
            best_first(reasons);
        }
        Ok(())
    }

    /// The reasons of the cards `on_page`, read from the rows of their hits
    /// in `found` and ranked as [`WorkGraph::keyword`] ranks them; only these
    /// rows are read.
    async fn page_reasons(
        &self,
        narrow: &mut Narrow<'_>,
        found: &[SearchHit],
        placed: &HashMap<NodeId, (usize, Role)>,
        on_page: &HashSet<usize>,
        asked: &Asked,
        sought: &BTreeSet<String>,
    ) -> Result<super::Ranked, WorkError> {
        let hits: Vec<SearchHit> = found
            .iter()
            .filter(|hit| {
                placed
                    .get(&hit.id)
                    .is_some_and(|(card, _)| on_page.contains(card))
            })
            .cloned()
            .collect();
        let mut rows: Vec<NodeId> = hits.iter().map(|hit| hit.id.clone()).collect();
        rows.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        rows.dedup();
        self.read_pieces(narrow, &rows, false).await?;
        // Every count was made from the index, over every hit.
        let mut counted_already = BoardSearchReport::default();
        self.keyword_ranked(
            &narrow.board,
            &hits,
            asked,
            sought,
            false,
            &mut counted_already,
        )
    }

    /// Adds the pieces among `ids` to the board: each id that is a piece of
    /// a card this reader may read, as that card's thread holds it. With
    /// `every`, each piece's text is read; without, only a piece on a card
    /// the filters keep, since no other is ranked.
    async fn read_pieces(
        &self,
        narrow: &mut Narrow<'_>,
        ids: &[NodeId],
        every: bool,
    ) -> Result<(), WorkError> {
        let located = self.locate(narrow, ids).await?;
        let mut unread: Vec<(NodeId, usize, Role)> = Vec::new();
        for (id, (card, role)) in located {
            let holder = &narrow.board.cards[card];
            if !every && !holder.kept {
                // Never ranked: a hit on a card the filters leave out is
                // passed over before its text is looked at.
                narrow.board.pieces.insert(
                    id,
                    Piece {
                        card,
                        fields: Vec::new(),
                        embed: None,
                        vector_field: MatchField::Body,
                        hides_names: false,
                    },
                );
                continue;
            }
            if matches!(role, Role::Own) && holder.kind == CardKind::RunStep {
                let key = holder.key.clone();
                narrow.board.pieces.insert(
                    id,
                    Piece {
                        card,
                        fields: vec![(MatchField::StepKey, key)],
                        embed: None,
                        vector_field: MatchField::StepKey,
                        hides_names: false,
                    },
                );
                continue;
            }
            unread.push((id, card, role));
        }
        if unread.is_empty() {
            return Ok(());
        }
        let wanted: Vec<NodeId> = unread.iter().map(|(id, _, _)| id.clone()).collect();
        let mut rows = self.rows_at(&wanted, narrow.at).await?;
        narrow.rows_read += rows.len();
        for (id, card, role) in unread {
            let row = rows.remove(&id).ok_or_else(|| {
                WorkError::Storage(StorageError::NodeNotFound {
                    scope: self.scope.clone(),
                    id: id.clone(),
                })
            })?;
            let node = crate::decode(&row)?;
            let piece = match role {
                Role::Own => {
                    let piece = Piece {
                        card,
                        fields: vec![
                            (MatchField::Title, node.title.clone().unwrap_or_default()),
                            (MatchField::Body, node.body.clone()),
                        ],
                        embed: Some(super::joined(node.title.as_deref(), &node.body)),
                        vector_field: MatchField::Body,
                        hides_names: false,
                    };
                    narrow.cards_read.insert(id.clone(), node);
                    piece
                }
                Role::On => {
                    let field = match node.kind {
                        WorkNodeKind::Comment => MatchField::Comment,
                        WorkNodeKind::Outcome => MatchField::Outcome,
                        WorkNodeKind::Question => MatchField::Question,
                        other => {
                            return Err(WorkError::Corrupt {
                                id: node.id,
                                reason: format!("{other:?} node is `on` a card"),
                            });
                        }
                    };
                    text_piece(card, field, &node)
                }
                Role::Answer => text_piece(card, MatchField::Answer, &node),
                Role::File => Piece {
                    card,
                    fields: vec![(MatchField::Attachment, node.body.clone())],
                    embed: None,
                    vector_field: MatchField::Attachment,
                    hides_names: false,
                },
            };
            narrow.board.pieces.insert(id, piece);
        }
        Ok(())
    }

    /// The card each of `ids` is a piece of, and how, read from the edges
    /// alone: a card is its own; a comment, outcome or question is its `on`
    /// card's; an answer is its question's card's; a file is the card of
    /// what it is attached to. An id on no card this reader may read is left
    /// out. Where the edges name more than one card, the last in id order is
    /// the one, as the whole board read keeps the last card's thread.
    async fn locate(
        &self,
        narrow: &mut Narrow<'_>,
        ids: &[NodeId],
    ) -> Result<Vec<(NodeId, (usize, Role))>, WorkError> {
        let kinds: Vec<String> = THREAD_EDGES
            .iter()
            .map(|kind| kind.as_str().to_owned())
            .collect();
        let mut out: HashMap<NodeId, Vec<Edge>> = HashMap::new();
        let mut seen: HashSet<NodeId> = HashSet::new();
        // Only a row of card text, or one a file can hang on, leads to a card:
        // a receipt, notice or draft the index names is passed over unread.
        let mut frontier: Vec<NodeId> = ids
            .iter()
            .filter(|id| leads_to_card(id))
            .filter(|id| seen.insert((*id).clone()))
            .cloned()
            .collect();
        for _ in 0..THREAD_HOPS {
            if frontier.is_empty() {
                break;
            }
            let edges: Vec<Edge> = self
                .storage
                .edges_by_ids_at(&self.scope, &frontier, false, &kinds, narrow.at)
                .try_collect()
                .await?;
            narrow.rows_read += edges.len();
            frontier.clear();
            for edge in edges {
                if leads_to_card(&edge.to) && seen.insert(edge.to.clone()) {
                    frontier.push(edge.to.clone());
                }
                out.entry(edge.from.clone()).or_default().push(edge);
            }
        }
        let index = &narrow.index;
        let targets = |from: &NodeId, kind: WorkEdgeKind| -> Vec<&NodeId> {
            out.get(from)
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .filter(|edge| edge.relation_kind.as_deref() == Some(kind.as_str()))
                .map(|edge| &edge.to)
                .collect()
        };
        // The card an entry is `on`, of those this reader may read.
        let on_card = |entry: &NodeId| -> Option<usize> {
            targets(entry, WorkEdgeKind::On)
                .into_iter()
                .filter_map(|to| index.get(to).copied())
                .max_by(|a, b| {
                    narrow.board.cards[*a]
                        .id
                        .as_str()
                        .cmp(narrow.board.cards[*b].id.as_str())
                })
        };
        // An answer's card: through the question it answers.
        let answer_card = |answer: &NodeId| -> Option<usize> {
            targets(answer, WorkEdgeKind::Answers)
                .into_iter()
                .filter(|q| WorkNodeKind::of_id(q) == Some(WorkNodeKind::Question))
                .filter_map(on_card)
                .max_by(|a, b| {
                    narrow.board.cards[*a]
                        .id
                        .as_str()
                        .cmp(narrow.board.cards[*b].id.as_str())
                })
        };
        let entry_card = |holder: &NodeId| -> Option<usize> {
            match WorkNodeKind::of_id(holder) {
                Some(WorkNodeKind::Card) => index.get(holder).copied(),
                Some(WorkNodeKind::Answer) => answer_card(holder),
                Some(_) => on_card(holder),
                None => None,
            }
        };
        let mut located = Vec::new();
        for id in ids {
            let found = match WorkNodeKind::of_id(id) {
                Some(WorkNodeKind::Card) => index.get(id).map(|card| (*card, Role::Own)),
                Some(WorkNodeKind::Comment | WorkNodeKind::Outcome | WorkNodeKind::Question) => {
                    on_card(id).map(|card| (card, Role::On))
                }
                Some(WorkNodeKind::Answer) => answer_card(id).map(|card| (card, Role::Answer)),
                Some(WorkNodeKind::Attachment) => targets(id, WorkEdgeKind::AttachedTo)
                    .into_iter()
                    .filter_map(entry_card)
                    .max_by(|a, b| {
                        narrow.board.cards[*a]
                            .id
                            .as_str()
                            .cmp(narrow.board.cards[*b].id.as_str())
                    })
                    .map(|card| (card, Role::File)),
                _ => None,
            };
            if let Some(found) = found {
                located.push((id.clone(), found));
            }
        }
        Ok(located)
    }

    /// Fills in what the page shows of each of `shown`: its title, from its
    /// row, and with `find_waiting`, whether it waits, from its questions'
    /// edges.
    async fn read_shown(
        &self,
        narrow: &mut Narrow<'_>,
        shown: &[usize],
        find_waiting: bool,
        ahead: &DecisionsAhead,
    ) -> Result<(), WorkError> {
        if shown.is_empty() {
            return Ok(());
        }
        let unread: Vec<NodeId> = shown
            .iter()
            .map(|idx| narrow.board.cards[*idx].id.clone())
            .filter(|id| !narrow.cards_read.contains_key(id))
            .collect();
        let mut rows = self.rows_at(&unread, narrow.at).await?;
        narrow.rows_read += rows.len();
        for id in unread {
            let row = rows.remove(&id).ok_or_else(|| {
                WorkError::Storage(StorageError::NodeNotFound {
                    scope: self.scope.clone(),
                    id: id.clone(),
                })
            })?;
            narrow.cards_read.insert(id, crate::decode(&row)?);
        }
        for idx in shown {
            let card = &mut narrow.board.cards[*idx];
            card.title = narrow
                .cards_read
                .get(&card.id)
                .and_then(|node| node.title.clone());
        }
        if !find_waiting {
            return Ok(());
        }
        let ids: Vec<NodeId> = shown
            .iter()
            .map(|idx| narrow.board.cards[*idx].id.clone())
            .collect();
        let on: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                &ids,
                true,
                &[WorkEdgeKind::On.as_str().to_owned()],
                narrow.at,
            )
            .try_collect()
            .await?;
        narrow.rows_read += on.len();
        let questions: Vec<NodeId> = on
            .iter()
            .filter(|edge| WorkNodeKind::of_id(&edge.from) == Some(WorkNodeKind::Question))
            .map(|edge| edge.from.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let answered = self
            .answered_at(&questions, narrow.at, &mut narrow.rows_read)
            .await?;
        let waits: HashSet<&NodeId> = on
            .iter()
            .filter(|edge| {
                WorkNodeKind::of_id(&edge.from) == Some(WorkNodeKind::Question)
                    && !answered.contains(&edge.from)
                    && ahead.on_question(&edge.from).is_none()
            })
            .map(|edge| &edge.to)
            .collect();
        for idx in shown {
            let card = &mut narrow.board.cards[*idx];
            if waits.contains(&card.id) && !card.states.contains(&CardState::Waiting) {
                card.states.push(CardState::Waiting);
                card.states.sort();
            }
        }
        Ok(())
    }

    /// Every card a question nobody has answered is `on`, with no decision
    /// ahead on it: the cards in Waiting. Read from the questions' ids and
    /// edges, no row's content.
    async fn waiting_cards_at(
        &self,
        at: Snapshot,
        ahead: &DecisionsAhead,
        rows_read: &mut usize,
    ) -> Result<HashSet<NodeId>, WorkError> {
        let questions: Vec<NodeId> = self
            .storage
            .node_ids(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![WorkNodeKind::Question.as_str().into()],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        *rows_read += questions.len();
        let answered = self.answered_at(&questions, at, rows_read).await?;
        let open: Vec<NodeId> = questions
            .into_iter()
            .filter(|q| !answered.contains(q) && ahead.on_question(q).is_none())
            .collect();
        if open.is_empty() {
            return Ok(HashSet::new());
        }
        let on: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                &open,
                false,
                &[WorkEdgeKind::On.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        *rows_read += on.len();
        Ok(on.into_iter().map(|edge| edge.to).collect())
    }

    /// Which of `questions` some row answers at `at`.
    async fn answered_at(
        &self,
        questions: &[NodeId],
        at: Snapshot,
        rows_read: &mut usize,
    ) -> Result<HashSet<NodeId>, WorkError> {
        if questions.is_empty() {
            return Ok(HashSet::new());
        }
        let answers: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                questions,
                true,
                &[WorkEdgeKind::Answers.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        *rows_read += answers.len();
        Ok(answers.into_iter().map(|edge| edge.to).collect())
    }

    /// The open rows of `ids` at `at`, by id.
    async fn rows_at(
        &self,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<HashMap<NodeId, Node>, WorkError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, ids, at)
            .try_collect()
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| (row.core.id.clone(), row))
            .collect())
    }
}
