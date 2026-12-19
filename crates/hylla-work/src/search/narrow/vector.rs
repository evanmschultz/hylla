//! The meaning part of a narrow board search. Which pieces of text the board
//! holds is read from each card's thread edges, never from their rows; the
//! exact vector scan gives every stored vector its score; and only a piece on
//! a kept card with no vector yet has its row read, for whether the model
//! refused it. So past the scan, which reads every vector in the board's
//! scope, a search costs the board's cards and thread edges, and the rows of
//! the kept pieces that hold no vector. Such a piece is counted, never
//! embedded: the search embeds its query alone.
//!
//! With comments on, Compact files project the change flag during the thread
//! walk. Other stores read each kept comment's payload to exclude those lines.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use futures::TryStreamExt;
use hylla_model::{Edge, NodeId, Snapshot};
use hylla_storage::StorageError;

use crate::embed::BoardVectors;
use crate::search::steps::{Part, SearchStep, SearchSteps};
use crate::search::{
    BoardSearchReport, Card, CardKind, Found, MatchField, MatchReason, MatchVia, Meaning, Ranked,
};
use crate::{WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind};

/// A piece of card text the meaning part ranks: the card it is on, and the field
/// a match on it reports.
struct Meant {
    card: usize,
    field: MatchField,
}

/// What the meaning part reads of a narrow search: the pin and, for each card in
/// board order, its id, whether it is a board card, and whether the filters
/// keep it. A copy, so the keyword part may write the rest of the search while
/// this part runs.
pub(super) struct Sight {
    at: Snapshot,
    ids: Vec<NodeId>,
    board: Vec<bool>,
    kept: Vec<bool>,
}

impl Sight {
    pub(super) fn of(at: Snapshot, cards: &[Card]) -> Self {
        Self {
            at,
            ids: cards.iter().map(|c| c.id.clone()).collect(),
            board: cards.iter().map(|c| c.kind == CardKind::Board).collect(),
            kept: cards.iter().map(|c| c.kept).collect(),
        }
    }
}

/// What the meaning part found: its ranks, what it counted in the report's
/// meaning fields, and the node and edge rows it read.
pub(super) struct MeaningRead {
    pub(super) ranked: Ranked,
    pub(super) report: BoardSearchReport,
    pub(super) rows: usize,
}

/// The embeddable pieces of the board's cards, as the whole board read holds
/// them, and every row their threads name, embeddable or not.
struct Pieces {
    meant: HashMap<NodeId, Meant>,
    known: HashSet<NodeId>,
    check_comment_rows: bool,
}

impl WorkGraph {
    /// Vector ranking as the whole board read ranks it: embeds the query, then
    /// scores every vector in this board's scope exactly, through the corpus
    /// vector search. A kept piece with no vector is counted as that read
    /// counts it: in `not_embedded` when the model's cap refused it, otherwise
    /// in `not_embedded_yet`, whether it waits for the embed worker, is held
    /// by policy or failed.
    ///
    /// Its time and rows are recorded in `steps`.
    pub(super) async fn narrow_vector(
        &self,
        sight: &Sight,
        meaning: crate::search::Meaning<&BoardVectors>,
        text: &str,
        steps: &SearchSteps,
    ) -> Result<MeaningRead, WorkError> {
        let started = steps.start(SearchStep::MeaningPart);
        let mut report = BoardSearchReport::default();
        let mut rows = 0;
        let ranked = self
            .meaning_ranked(sight, meaning, text, &mut report, &mut rows, steps)
            .await?;
        steps.read(Part::Meaning, rows);
        steps.ended(SearchStep::MeaningPart, started);
        Ok(MeaningRead {
            ranked,
            report,
            rows,
        })
    }

    async fn meaning_ranked(
        &self,
        sight: &Sight,
        meaning: crate::search::Meaning<&BoardVectors>,
        text: &str,
        report: &mut BoardSearchReport,
        rows_read: &mut usize,
        steps: &SearchSteps,
    ) -> Result<Ranked, WorkError> {
        let scanned = match meaning {
            Meaning::Ready(vectors) => {
                let k = NonZeroU32::MAX;
                self.scan_meaning(
                    vectors,
                    text,
                    k,
                    usize::try_from(k.get()).unwrap_or(usize::MAX),
                    steps,
                )
                .await?
            }
            Meaning::Pending { comments } => Meaning::Pending { comments },
        };
        let (vectors, hits) = match scanned {
            Meaning::Ready(pair) => pair,
            Meaning::Pending { comments } => {
                let pieces = self.meant_pieces(sight, comments, rows_read, steps).await?;
                let mut comment_ids = Vec::new();
                for (id, piece) in pieces.meant {
                    if sight.kept[piece.card] {
                        if pieces.check_comment_rows && piece.field == MatchField::Comment {
                            comment_ids.push(id);
                        } else {
                            report.not_embedded_yet += 1;
                        }
                    }
                }
                let rows = self.rows_at(&comment_ids, sight.at).await?;
                *rows_read += rows.len();
                for id in comment_ids {
                    let row = rows.get(&id).ok_or_else(|| StorageError::NodeNotFound {
                        scope: self.scope.clone(),
                        id,
                    })?;
                    if !crate::decode(row)?.is_board_change() {
                        report.not_embedded_yet += 1;
                    }
                }
                return Ok(Ranked::default());
            }
        };

        let comments = vectors.embeds_comments();
        let Pieces {
            mut meant,
            known,
            check_comment_rows,
        } = self.meant_pieces(sight, comments, rows_read, steps).await?;
        // Unscored pieces still need their rejection status. Only stores without
        // projected flags need to check comments that already have a vector.
        let have: HashSet<NodeId> = hits.iter().map(|h| h.id.clone()).collect();
        let mut wanted: Vec<NodeId> = meant
            .iter()
            .filter(|(id, piece)| {
                sight.kept[piece.card]
                    && (!have.contains(*id)
                        || (check_comment_rows && piece.field == MatchField::Comment))
            })
            .map(|(id, _)| id.clone())
            .collect();
        wanted.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let rows = self.rows_at(&wanted, sight.at).await?;
        *rows_read += rows.len();
        let row_of = |id: &NodeId| {
            rows.get(id).ok_or_else(|| {
                WorkError::Storage(StorageError::NodeNotFound {
                    scope: self.scope.clone(),
                    id: id.clone(),
                })
            })
        };
        for id in &wanted {
            // A board-change line is never embedded nor scored.
            if crate::decode(row_of(id)?)?.is_board_change() {
                meant.remove(id);
            }
        }

        // A hit on no embeddable piece is passed over when a row of it is open at
        // the pin, and counted as newer than this view when none is.
        let unplaced: Vec<NodeId> = hits
            .iter()
            .map(|hit| &hit.id)
            .filter(|id| !meant.contains_key(*id) && !known.contains(*id))
            .cloned()
            .collect();
        let present = self.rows_at(&unplaced, sight.at).await?;
        *rows_read += present.len();
        let mut ranked = Ranked::default();
        let mut embedded: HashSet<NodeId> = HashSet::new();
        for hit in hits {
            let found = Found {
                id: hit.id,
                score: hit.score,
            };
            let Some(piece) = meant.get(&found.id) else {
                if !known.contains(&found.id) && !present.contains_key(&found.id) {
                    report.newer_than_view += 1;
                }
                continue;
            };
            embedded.insert(found.id.clone());
            if !sight.kept[piece.card] {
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
                            field: piece.field,
                            node: found.id,
                            score,
                            terms: Vec::new(),
                        }],
                    ),
                );
            }
        }
        // A piece with no vector had no hit, so its row was read above.
        let mut refused: Vec<NodeId> = Vec::new();
        for (id, piece) in &meant {
            if !sight.kept[piece.card] || embedded.contains(id) {
                continue;
            }
            if row_of(id)?.core.embedding_rejected {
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

    /// The pieces the whole board read would embed for every card this search
    /// reads, found from the `on` and `answers` edges of their threads: a board
    /// card's own text, each question, outcome and answer, and each comment when
    /// `comments` is on. Where one row is a piece of two cards, the later card
    /// in id order holds it, as the whole read's last card does.
    async fn meant_pieces(
        &self,
        sight: &Sight,
        comments: bool,
        rows_read: &mut usize,
        steps: &SearchSteps,
    ) -> Result<Pieces, WorkError> {
        let started = steps.start(SearchStep::ThreadWalk);
        let at = sight.at;
        // Keep dropped cards in the walk for hit accounting, but never read
        // their comment content. The last card in id order still wins below.
        let (on, lines, check_comment_rows) = if comments
            && self.format == crate::BoardFormat::Compact
            && let Some(file) = &self.file
        {
            let mut kept = Vec::new();
            let mut dropped = Vec::new();
            for (id, &keep) in sight.ids.iter().zip(&sight.kept) {
                if keep {
                    kept.push(id.clone());
                } else {
                    dropped.push(id.clone());
                }
            }
            let (mut on, lines) = file
                .work_thread_ends_at(&self.scope, &kept, at)
                .await
                .map_err(StorageError::from)?;
            on.extend(self.edges_into_at(&dropped, WorkEdgeKind::On, at).await?);
            (on, lines, false)
        } else {
            (
                self.edges_into_at(&sight.ids, WorkEdgeKind::On, at).await?,
                HashSet::new(),
                comments,
            )
        };
        *rows_read += on.len();
        let mut questions: Vec<NodeId> = on
            .iter()
            .filter(|(_, from)| WorkNodeKind::of_id(from) == Some(WorkNodeKind::Question))
            .map(|(_, from)| from.clone())
            .collect();
        questions.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        questions.dedup();
        let answers = self
            .edges_into_at(&questions, WorkEdgeKind::Answers, at)
            .await?;
        *rows_read += answers.len();
        let by_target = |ends: &[(NodeId, NodeId)]| {
            let mut into: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
            for (to, from) in ends {
                into.entry(to.clone()).or_default().push(from.clone());
            }
            into
        };
        let entries_of = by_target(on.as_slice());
        let answers_of = by_target(answers.as_slice());
        let mut meant = HashMap::new();
        let mut known = HashSet::new();
        for (idx, card) in sight.ids.iter().enumerate() {
            known.insert(card.clone());
            if sight.board[idx] {
                meant.insert(
                    card.clone(),
                    Meant {
                        card: idx,
                        field: MatchField::Body,
                    },
                );
            }
            for entry in entries_of.get(card).map_or(&[][..], Vec::as_slice) {
                known.insert(entry.clone());
                let field = match WorkNodeKind::of_id(entry) {
                    Some(WorkNodeKind::Comment) => MatchField::Comment,
                    Some(WorkNodeKind::Outcome) => MatchField::Outcome,
                    Some(WorkNodeKind::Question) => MatchField::Question,
                    other => {
                        return Err(WorkError::Corrupt {
                            id: entry.clone(),
                            reason: format!("{other:?} node is `on` a card"),
                        });
                    }
                };
                if field == MatchField::Question {
                    for answer in answers_of.get(entry).map_or(&[][..], Vec::as_slice) {
                        known.insert(answer.clone());
                        meant.insert(
                            answer.clone(),
                            Meant {
                                card: idx,
                                field: MatchField::Answer,
                            },
                        );
                    }
                }
                if field == MatchField::Comment && (!comments || lines.contains(entry)) {
                    // Never embedded: the piece is there, and no vector ranks it.
                    meant.remove(entry);
                } else {
                    meant.insert(entry.clone(), Meant { card: idx, field });
                }
            }
        }
        steps.ended(SearchStep::ThreadWalk, started);
        Ok(Pieces {
            meant,
            known,
            check_comment_rows,
        })
    }

    /// The `(to, from)` ends of the `kind` edges into `ids` open at `at`,
    /// sorted by both ends. The board file maps only the two ends and sorts
    /// nothing in SQLite, which keeps this walk of every card's thread a small
    /// part of a whole board read; storage handed in whole reads the edges.
    async fn edges_into_at(
        &self,
        ids: &[NodeId],
        kind: WorkEdgeKind,
        at: Snapshot,
    ) -> Result<Vec<(NodeId, NodeId)>, WorkError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut ends = match &self.file {
            Some(file) => file
                .edge_ends_into_at(&self.scope, ids, kind.as_str(), at)
                .await
                .map_err(StorageError::from)?,
            None => {
                let edges: Vec<Edge> = self
                    .storage
                    .edges_by_ids_at(&self.scope, ids, true, &[kind.as_str().to_owned()], at)
                    .try_collect()
                    .await?;
                edges.into_iter().map(|edge| (edge.to, edge.from)).collect()
            }
        };
        ends.sort_by(|a, b| (a.0.as_str(), a.1.as_str()).cmp(&(b.0.as_str(), b.1.as_str())));
        Ok(ends)
    }
}
