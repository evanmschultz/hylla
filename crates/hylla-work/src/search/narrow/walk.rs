//! A page of a keyword search read from its hits best first, so its cost
//! follows the page, not the hits: a sentence whose words most cards hold
//! reads a few times the page's hits, not every row that holds a word.
//!
//! The index ranks the hits; the walk reads them in that order, in pages that
//! grow four times each, and stops once the page is sure and one card past it is found.
//! A card's score is the best score of its hits, and no hit after those read
//! scores above the last one read, so a card with no hit read yet, or with a
//! hit still to come, ends at or below that floor. A card whose score is
//! above the floor holds its place for good, so once the page's cards are
//! all above it, no card can come between them. Ties go by card id, as the
//! whole read orders them, so a card at the floor never takes a place above
//! it; the index orders equal scores by row instead, so when the page's last
//! card ties with others, every hit at that score is read. A hit of a row
//! whose words are hidden names scores 0, so the floor is never taken below
//! 0.
//!
//! A card on the page shows every reason it holds, and with `every_word` a
//! card matches only when all its hits hold every word, so such a card has
//! the rest of its hits read at once: the rows of its thread, found by its
//! edges, scored by the same match ([`hylla_storage::Storage::keyword_hits_of`]).
//!
//! The count says at least how many cards matched, unless every hit was read.
//! The other counts cover what was read.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::num::{NonZeroU32, NonZeroUsize};

use futures::TryStreamExt;
use hylla_model::{Edge, NodeId, SearchHit};
use hylla_storage::StorageError;

use super::super::{
    Asked, BoardSearchReport, MatchCount, MatchReason, Ranked, best_first, keyword_drain_query,
    words,
};
use super::{Narrow, Paged, Role, in_field};
use crate::{WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind};

/// How the walk learns which words a hit holds in its own text.
enum Check {
    /// From the index's list of its words, for the hits read alone, as
    /// [`WorkGraph::listed_keyword`] reads them for every hit.
    Listed {
        placed: HashMap<NodeId, (usize, Role)>,
        held: HashMap<NodeId, BTreeSet<String>>,
    },
    /// From each hit's row, as [`WorkGraph::narrow_keyword`] reads it.
    Read,
}

/// What the hits read say of one kept card.
struct Tally {
    /// The best score of its hits that hold a word sought.
    score: f64,
    /// The words sought its hits hold.
    held: BTreeSet<String>,
    /// Every hit of the card has been read.
    complete: bool,
}

/// What the walk has read so far.
struct Walk {
    asked: Asked,
    sought: BTreeSet<String>,
    sent: String,
    check: Check,
    /// Every hit read, in the order read.
    found: Vec<SearchHit>,
    seen: HashSet<NodeId>,
    tallies: HashMap<usize, Tally>,
    /// The score of the last hit read in the index's order: no hit after it
    /// scores higher.
    floor: f64,
    /// Every hit was read.
    ended: bool,
}

/// What the cards read so far say of the page.
enum Verdict {
    /// The page is sure and one card past it is known, or every hit is read:
    /// how many cards are known to match.
    Sure(MatchCount),
    /// These cards may hold the page's place, but whether they match waits on
    /// hits not read yet.
    Complete(Vec<usize>),
    /// More hits must be read.
    Read,
}

/// The first page of hits read for a page that ends at `end`: two hits for
/// each card the page and the card past it need, so a page whose cards each
/// hold a hit or two is sure after one read.
fn first_read(end: usize) -> NonZeroU32 {
    let rows = end.saturating_add(1).saturating_mul(2).max(16);
    NonZeroU32::new(u32::try_from(rows).unwrap_or(u32::MAX)).unwrap_or(NonZeroU32::MIN)
}

impl Walk {
    /// Whether the card at `card` matches, as far as its hits read say:
    /// `None` while it waits on hits not read.
    fn matches(&self, card: usize, every_word: bool) -> Option<bool> {
        let tally = &self.tallies[&card];
        if !every_word {
            return Some(true);
        }
        let held: BTreeSet<&str> = tally.held.iter().map(String::as_str).collect();
        if self.asked.all_held(&held) {
            Some(true)
        } else if tally.complete || self.ended {
            Some(false)
        } else {
            None
        }
    }

    /// The cards with a hit that holds a word, best first, the id breaking
    /// a tie, as [`Ranked::order`] orders them.
    fn order(&self, narrow: &Narrow<'_>) -> Vec<usize> {
        let cards = &narrow.board.cards;
        let mut order: Vec<usize> = self.tallies.keys().copied().collect();
        order.sort_by(|a, b| {
            self.tallies[b]
                .score
                .total_cmp(&self.tallies[a].score)
                .then_with(|| cards[*a].id.as_str().cmp(cards[*b].id.as_str()))
        });
        order
    }

    /// What the cards read so far say of a page that ends at `end`.
    fn verdict(&self, narrow: &Narrow<'_>, end: usize) -> Verdict {
        let every_word = narrow.req.every_word;
        let order = self.order(narrow);
        if self.ended {
            let matched = order
                .iter()
                .filter(|card| self.matches(**card, every_word) == Some(true))
                .count();
            return Verdict::Sure(MatchCount::Exactly(matched));
        }
        let bound = self.floor.max(0.0);
        let mut placed = 0;
        let mut waiting = Vec::new();
        let mut cut = None;
        for (at, card) in order.iter().enumerate() {
            if placed == end {
                cut = Some(at);
                break;
            }
            // At or below the floor, a card can still rise or be passed.
            if self.tallies[card].score <= bound {
                break;
            }
            match self.matches(*card, every_word) {
                Some(true) if waiting.is_empty() => placed += 1,
                Some(_) => {}
                None => waiting.push(*card),
            }
        }
        if !waiting.is_empty() {
            return Verdict::Complete(waiting);
        }
        if placed == end && cut.is_none() {
            cut = Some(order.len());
        }
        let Some(cut) = cut else {
            return Verdict::Read;
        };
        // The page is sure; one card past it that surely matches says more
        // follow.
        let past = order[cut..]
            .iter()
            .filter(|card| self.matches(**card, every_word) == Some(true))
            .count();
        if past == 0 {
            return Verdict::Read;
        }
        Verdict::Sure(MatchCount::AtLeast(end + past))
    }
}

impl WorkGraph {
    /// One page of a keyword search, from `offset`, of at most `limit`
    /// cards, read from its hits best first: the same cards in the same
    /// order, with the same scores and reasons, as
    /// [`Self::narrow_keyword`] and [`Self::listed_keyword_page`] give.
    /// `None`, before anything is read or counted, from a store that cannot
    /// score a few rows alone.
    pub(super) async fn walked_keyword_page(
        &self,
        narrow: &mut Narrow<'_>,
        text: &str,
        offset: usize,
        limit: NonZeroUsize,
        report: &mut BoardSearchReport,
    ) -> Result<Option<Paged>, WorkError> {
        let probe = keyword_drain_query("", &self.scope, narrow.at, None, NonZeroU32::MIN);
        match self.storage.keyword_hits_of(probe, &[]).await {
            Ok(_) => {}
            Err(StorageError::WorkBoardReadUnsupported) => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        let end = offset.saturating_add(limit.get());
        let mut walk = self.walk_start(narrow, text).await?;
        let mut after = None;
        let mut rows = first_read(end);
        loop {
            match walk.verdict(narrow, end) {
                Verdict::Sure(matched) => {
                    return Ok(Some(
                        self.walked_page(narrow, walk, matched, offset, end, report)
                            .await?,
                    ));
                }
                Verdict::Complete(cards) => {
                    self.complete(narrow, &mut walk, &cards, report).await?;
                }
                Verdict::Read => {
                    let page = hylla_search::search(
                        self.storage.as_ref(),
                        keyword_drain_query(&walk.sent, &self.scope, narrow.at, after, rows),
                    )
                    .await?;
                    report.keyword_hits_read += page.items.len();
                    // The hits come best first across reads; within one read
                    // the work kinds carry no bonus that could reorder them.
                    for hit in &page.items {
                        walk.floor = walk.floor.min(f64::from(hit.score));
                    }
                    self.take_hits(narrow, &mut walk, page.items, report)
                        .await?;
                    after = page.next_cursor;
                    walk.ended = after.is_none();
                    // Each read sorts every hit, so a few large reads cost
                    // less than many small ones when the page needs many.
                    rows = rows.saturating_mul(NonZeroU32::new(4).expect("4 is not zero"));
                }
            }
        }
    }

    /// The words the walk asks the index for, and how it checks each hit's
    /// text, as [`Self::listed_keyword`] or [`Self::narrow_keyword`] decides
    /// them.
    async fn walk_start(&self, narrow: &mut Narrow<'_>, text: &str) -> Result<Walk, WorkError> {
        let asked = Asked::of(text);
        let ascii = asked
            .whole
            .iter()
            .chain(&asked.prefix)
            .all(|w| w.is_ascii());
        let listed = if ascii {
            match self
                .storage
                .keyword_terms_at(&self.scope, &[], asked.prefix.as_deref(), narrow.at)
                .await
            {
                Ok(listed) => listed,
                Err(StorageError::WorkBoardReadUnsupported) => None,
                Err(error) => return Err(error.into()),
            }
        } else {
            None
        };
        let (sought, check) = match listed {
            Some(listed) => {
                // The words the last word stands for: those on rows of a card
                // this reader may read, in the text each row is read as.
                let mut ids: Vec<NodeId> = listed.iter().map(|term| term.id.clone()).collect();
                ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
                ids.dedup();
                let placed: HashMap<NodeId, (usize, Role)> =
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
                let check = Check::Listed {
                    placed,
                    held: HashMap::new(),
                };
                (sought, check)
            }
            None => {
                if let Some(prefix) = &asked.prefix {
                    let candidates = self
                        .storage
                        .keyword_prefix_ids(&self.scope, prefix, narrow.at)
                        .await?;
                    self.read_pieces(narrow, &candidates, true).await?;
                }
                (asked.sought(&narrow.board), Check::Read)
            }
        };
        let sent = sought
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        Ok(Walk {
            asked,
            sought,
            sent,
            check,
            found: Vec::new(),
            seen: HashSet::new(),
            tallies: HashMap::new(),
            floor: f64::INFINITY,
            ended: false,
        })
    }

    /// Counts `hits` not read before: where each sits, the words it holds in
    /// its own text, and its card's score, as [`Self::keyword_ranked`] and
    /// [`Self::listed_keyword`] count every hit.
    async fn take_hits(
        &self,
        narrow: &mut Narrow<'_>,
        walk: &mut Walk,
        hits: Vec<SearchHit>,
        report: &mut BoardSearchReport,
    ) -> Result<(), WorkError> {
        let hits: Vec<SearchHit> = hits
            .into_iter()
            .filter(|hit| walk.seen.insert(hit.id.clone()))
            .collect();
        let mut ids: Vec<NodeId> = hits.iter().map(|hit| hit.id.clone()).collect();
        ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        ids.dedup();
        match &mut walk.check {
            Check::Read => {
                ids.retain(|id| !narrow.board.pieces.contains_key(id));
                self.read_pieces(narrow, &ids, false).await?;
            }
            Check::Listed { placed, held } => {
                let unplaced: Vec<NodeId> = ids
                    .iter()
                    .filter(|id| !placed.contains_key(*id))
                    .cloned()
                    .collect();
                placed.extend(self.locate(narrow, &unplaced).await?);
                let sought: Vec<String> = walk.sought.iter().cloned().collect();
                let terms = self
                    .storage
                    .keyword_terms_of(&self.scope, &sought, &ids, narrow.at)
                    .await?
                    .ok_or(WorkError::Storage(StorageError::WorkBoardReadUnsupported))?;
                for term in terms {
                    if walk.sought.contains(&term.term)
                        && in_field(&narrow.board.cards, placed, &term.id, term.in_key)
                    {
                        held.entry(term.id).or_default().insert(term.term);
                    }
                }
            }
        }
        for hit in &hits {
            let (card, score, terms) = match &walk.check {
                Check::Read => {
                    let Some(piece) = narrow.board.pieces.get(&hit.id) else {
                        self.refuse_foreign(&hit.id)?;
                        continue;
                    };
                    if !narrow.board.cards[piece.card].kept {
                        continue;
                    }
                    // bm25 scores the whole stored row, so a hidden name that
                    // matches would raise this score: it says nothing here.
                    let score = if piece.hides_names {
                        0.0
                    } else {
                        f64::from(hit.score)
                    };
                    let terms: BTreeSet<String> = piece
                        .fields
                        .iter()
                        .flat_map(|(_, text)| {
                            words(text)
                                .intersection(&walk.sought)
                                .cloned()
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    (piece.card, score, terms)
                }
                Check::Listed { placed, held } => {
                    let Some((card, _)) = placed.get(&hit.id) else {
                        self.refuse_foreign(&hit.id)?;
                        continue;
                    };
                    if !narrow.board.cards[*card].kept {
                        continue;
                    }
                    let terms = held.get(&hit.id).cloned().unwrap_or_default();
                    (*card, f64::from(hit.score), terms)
                }
            };
            if terms.is_empty() {
                report.metadata_only_hits += 1;
                continue;
            }
            let tally = walk.tallies.entry(card).or_insert(Tally {
                score: f64::NEG_INFINITY,
                held: BTreeSet::new(),
                complete: false,
            });
            tally.score = tally.score.max(score);
            tally.held.extend(terms);
        }
        walk.found.extend(hits);
        Ok(())
    }

    /// Reads every hit of `cards` not read yet: the rows of each card's
    /// thread, found by its edges, scored by the walk's match.
    async fn complete(
        &self,
        narrow: &mut Narrow<'_>,
        walk: &mut Walk,
        cards: &[usize],
        report: &mut BoardSearchReport,
    ) -> Result<(), WorkError> {
        let cards: Vec<usize> = cards
            .iter()
            .copied()
            .filter(|card| walk.tallies.get(card).is_none_or(|t| !t.complete))
            .collect();
        if cards.is_empty() {
            return Ok(());
        }
        let rows = self.thread_rows(narrow, &cards).await?;
        let hits = self
            .storage
            .keyword_hits_of(
                keyword_drain_query(&walk.sent, &self.scope, narrow.at, None, NonZeroU32::MAX),
                &rows,
            )
            .await?;
        let hits: Vec<SearchHit> = hits
            .into_iter()
            .filter(|hit| !walk.seen.contains(&hit.id))
            .collect();
        report.keyword_hits_read += hits.len();
        self.take_hits(narrow, walk, hits, report).await?;
        for card in cards {
            if let Some(tally) = walk.tallies.get_mut(&card) {
                tally.complete = true;
            }
        }
        Ok(())
    }

    /// Every row that can be a piece of one of `cards`, by the edges
    /// [`Self::locate`] walks the other way: each card; what is `on` it;
    /// what answers a question on it; and what is attached to any of those.
    /// A row the edges tie to more than one card is here for each of them,
    /// and the walk's count sends its hit to the card `locate` names.
    async fn thread_rows(
        &self,
        narrow: &mut Narrow<'_>,
        cards: &[usize],
    ) -> Result<Vec<NodeId>, WorkError> {
        let ids: Vec<NodeId> = cards
            .iter()
            .map(|card| narrow.board.cards[*card].id.clone())
            .collect();
        let at = narrow.at;
        let into = |kind: WorkEdgeKind, to: Vec<NodeId>| {
            let kinds = vec![kind.as_str().to_owned()];
            async move {
                if to.is_empty() {
                    return Ok::<Vec<Edge>, WorkError>(Vec::new());
                }
                Ok(self
                    .storage
                    .edges_by_ids_at(&self.scope, &to, true, &kinds, at)
                    .try_collect()
                    .await?)
            }
        };
        let on = into(WorkEdgeKind::On, ids.clone()).await?;
        let entries: Vec<NodeId> = on.iter().map(|edge| edge.from.clone()).collect();
        let questions: Vec<NodeId> = entries
            .iter()
            .filter(|id| WorkNodeKind::of_id(id) == Some(WorkNodeKind::Question))
            .cloned()
            .collect();
        let answers: Vec<NodeId> = into(WorkEdgeKind::Answers, questions)
            .await?
            .into_iter()
            .map(|edge| edge.from)
            .collect();
        let mut holders = ids;
        holders.extend(entries);
        holders.extend(answers);
        let files = into(WorkEdgeKind::AttachedTo, holders.clone()).await?;
        narrow.rows_read += on.len() + files.len();
        holders.extend(files.into_iter().map(|edge| edge.from));
        holders.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        holders.dedup();
        Ok(holders)
    }

    /// The page the walk found, its reasons read for its cards alone.
    async fn walked_page(
        &self,
        narrow: &mut Narrow<'_>,
        mut walk: Walk,
        matched: MatchCount,
        offset: usize,
        end: usize,
        report: &mut BoardSearchReport,
    ) -> Result<Paged, WorkError> {
        let every_word = narrow.req.every_word;
        let order: Vec<usize> = walk
            .order(narrow)
            .into_iter()
            .filter(|card| walk.matches(*card, every_word) == Some(true))
            .collect();
        let kept = narrow.board.cards.iter().filter(|c| c.kept).count();
        report.not_matched = match matched {
            MatchCount::Exactly(n) => kept - n,
            MatchCount::AtLeast(_) => walk
                .tallies
                .keys()
                .filter(|card| walk.matches(**card, every_word) == Some(false))
                .count(),
        };
        let end = end.min(matched.known());
        let shown: Vec<usize> = order
            .into_iter()
            .skip(offset)
            .take(end.saturating_sub(offset))
            .collect();
        // Each card shown gives every reason it holds.
        if !walk.ended {
            self.complete(narrow, &mut walk, &shown, report).await?;
        }
        let mut page: Vec<(usize, Option<f64>, Vec<MatchReason>)> = shown
            .iter()
            .map(|card| (*card, Some(walk.tallies[card].score), Vec::new()))
            .collect();
        let on_page: HashSet<usize> = shown.iter().copied().collect();
        let ranked = match &walk.check {
            Check::Read => {
                let hits: Vec<SearchHit> = walk
                    .found
                    .iter()
                    .filter(|hit| {
                        narrow
                            .board
                            .pieces
                            .get(&hit.id)
                            .is_some_and(|piece| on_page.contains(&piece.card))
                    })
                    .cloned()
                    .collect();
                // Every count was made as the hits were read.
                let mut counted_already = BoardSearchReport::default();
                self.keyword_ranked(
                    &narrow.board,
                    &hits,
                    &walk.asked,
                    &walk.sought,
                    false,
                    &mut counted_already,
                )?
            }
            Check::Listed { placed, .. } => {
                let placed = placed.clone();
                self.page_reasons(
                    narrow,
                    &walk.found,
                    &placed,
                    &on_page,
                    &walk.asked,
                    &walk.sought,
                )
                .await?
            }
        };
        let mut ranked: Ranked = ranked;
        for (card, _, reasons) in &mut page {
            if let Some((_, said)) = ranked.by_card.remove(card) {
                *reasons = said;
            }
            best_first(reasons);
        }
        Ok((page, matched, end))
    }
}
