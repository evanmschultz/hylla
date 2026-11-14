//! The meaning leg of a narrow board search. Which pieces of text the board
//! holds is read from each card's thread edges, never from their rows; the
//! exact vector scan gives every stored vector its score; and only a piece with
//! no vector yet has its row read, for its text and whether the model refused
//! it. So past the scan, which reads every vector in the board's scope, a search
//! costs the board's cards and thread edges, and the rows of what it embeds.
//!
//! With `embed_comments` on, which comments are board-change lines, never
//! embedded nor scored, is read from the new format's index of those lines,
//! so on a board file of that format no comment's row is read to know it. An
//! old-format file and storage handed in whole keep no such index, and there
//! every comment's row is read instead.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use futures::TryStreamExt;
use hylla_llm::EmbedOutcome;
use hylla_model::{Edge, EmbeddingFacet, NodeId, Snapshot, VectorSearchMode};
use hylla_storage::{EmbeddingOutcome, EmbeddingWrite, StorageError};

use super::Narrow;
use crate::embed::BoardVectors;
use crate::search::{
    BoardSearchReport, CardKind, Found, MatchField, MatchReason, MatchVia, Ranked, checked_scan,
    joined,
};
use crate::{WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind};

/// A piece of card text the meaning leg ranks: the card it is on, and the field
/// a match on it reports.
struct Meant {
    card: usize,
    field: MatchField,
}

/// The embeddable pieces of the board's cards, as the whole board read holds
/// them, and every row their threads name, embeddable or not.
struct Pieces {
    meant: HashMap<NodeId, Meant>,
    known: HashSet<NodeId>,
}

impl WorkGraph {
    /// Vector ranking as the whole board read ranks it: embeds what is missing,
    /// then scores every vector in this board's scope exactly, through the
    /// corpus vector search.
    pub(super) async fn narrow_vector(
        &self,
        narrow: &mut Narrow<'_>,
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
        // Every vector in scope is returned: a card's nearest piece can be any
        // of them. With no count of the board's rows read, the slots are the
        // most the scan can name, so no scan fills them.
        let k = NonZeroU32::MAX;
        let hits = hylla_search::vector_search(
            store,
            &query,
            k,
            Some(&self.scope),
            VectorSearchMode::Exact,
        )
        .await?;
        let hits = checked_scan(
            &self.artifact,
            hits,
            k,
            usize::try_from(k.get()).unwrap_or(usize::MAX),
        )?;

        let comments = vectors.embeds_comments();
        let Pieces { mut meant, known } = self.meant_pieces(narrow, comments).await?;
        let is_comment = |id: &NodeId| WorkNodeKind::of_id(id) == Some(WorkNodeKind::Comment);
        // The board's own record is never embedded, nor scored through a vector
        // stored for it. With comments off no comment is a piece to ask about.
        let lines_known = if comments {
            let asked: Vec<NodeId> = meant.keys().filter(|id| is_comment(id)).cloned().collect();
            match self.change_lines_among(&asked, narrow.at).await? {
                Some(lines) => {
                    narrow.rows_read += lines.len();
                    for line in &lines {
                        meant.remove(line);
                    }
                    true
                }
                None => false,
            }
        } else {
            true
        };
        let have: HashSet<NodeId> = hits.iter().map(|h| h.id.clone()).collect();
        let mut wanted: Vec<NodeId> = meant
            .keys()
            .filter(|id| !have.contains(*id) || (!lines_known && is_comment(id)))
            .cloned()
            .collect();
        wanted.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let rows = self.rows_at(&wanted, narrow.at).await?;
        narrow.rows_read += rows.len();
        let mut missing: Vec<(NodeId, String)> = Vec::new();
        for id in &wanted {
            let row = rows.get(id).ok_or_else(|| {
                WorkError::Storage(StorageError::NodeNotFound {
                    scope: self.scope.clone(),
                    id: id.clone(),
                })
            })?;
            let node = crate::decode(row)?;
            // An old-format file and storage handed in whole keep no index of
            // the lines, so here the row says.
            if node.is_board_change() {
                meant.remove(id);
                continue;
            }
            if have.contains(id) || row.core.embedding_rejected {
                continue;
            }
            missing.push((id.clone(), joined(node.title.as_deref(), &node.body)));
        }
        let mut scored: Vec<(NodeId, f32)> = hits.into_iter().map(|h| (h.id, h.score)).collect();
        if !missing.is_empty() {
            let texts: Vec<&str> = missing.iter().map(|(_, t)| t.as_str()).collect();
            let outcomes = vectors.embedder().embed(&texts).await?;
            writes.reserve(outcomes.len());
            let mut in_hand: Vec<(NodeId, f32)> = Vec::new();
            for ((id, _), outcome) in missing.iter().zip(outcomes) {
                let row = rows.get(id).ok_or_else(|| {
                    WorkError::Storage(StorageError::NodeNotFound {
                        scope: self.scope.clone(),
                        id: id.clone(),
                    })
                })?;
                writes.push(EmbeddingWrite {
                    node_id: id.clone(),
                    facet: EmbeddingFacet::Content,
                    expected_version_start: row.version.version_start,
                    expected_content_fingerprint: row.core.content_fingerprint(),
                    outcome: match outcome {
                        EmbedOutcome::Embedded(v) => {
                            report.embedded_now += 1;
                            // Scored by the index's own formula, so the score
                            // is the one the scan gives once saved.
                            let score = hylla_storage_sqlite::vector_score(&query, &v)
                                .map_err(|e| WorkError::Storage(e.into()))?;
                            in_hand.push((id.clone(), score));
                            EmbeddingOutcome::Embedded(v)
                        }
                        EmbedOutcome::TooLong { .. } => EmbeddingOutcome::RejectedOverCap,
                    },
                });
            }
            // Rank the pinned text before publication. A later concurrent edit
            // must not replace this search's score with its new vector.
            scored.extend(in_hand);
        }

        // A hit on no embeddable piece is passed over when a row of it is open at
        // the pin, and counted as newer than this view when none is.
        let unplaced: Vec<NodeId> = scored
            .iter()
            .map(|(id, _)| id)
            .filter(|id| !meant.contains_key(*id) && !known.contains(*id))
            .cloned()
            .collect();
        let present = self.rows_at(&unplaced, narrow.at).await?;
        narrow.rows_read += present.len();
        let mut ranked = Ranked::default();
        let mut embedded: HashSet<NodeId> = HashSet::new();
        for (id, score) in scored {
            let found = Found { id, score };
            let Some(piece) = meant.get(&found.id) else {
                if !known.contains(&found.id) && !present.contains_key(&found.id) {
                    report.newer_than_view += 1;
                }
                continue;
            };
            embedded.insert(found.id.clone());
            if !narrow.board.cards[piece.card].kept {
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
        let mut refused: Vec<NodeId> = meant
            .iter()
            .filter(|(id, piece)| narrow.board.cards[piece.card].kept && !embedded.contains(*id))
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

    /// The pieces the whole board read would embed for every card this search
    /// reads, found from the `on` and `answers` edges of their threads: a board
    /// card's own text, each question, outcome and answer, and each comment when
    /// `comments` is on. Where one row is a piece of two cards, the later card
    /// in id order holds it, as the whole read's last card does.
    async fn meant_pieces(
        &self,
        narrow: &mut Narrow<'_>,
        comments: bool,
    ) -> Result<Pieces, WorkError> {
        let at = narrow.at;
        let cards: Vec<NodeId> = narrow.board.cards.iter().map(|c| c.id.clone()).collect();
        let on = self.edges_into_at(&cards, WorkEdgeKind::On, at).await?;
        narrow.rows_read += on.len();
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
        narrow.rows_read += answers.len();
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
        for (idx, card) in narrow.board.cards.iter().enumerate() {
            known.insert(card.id.clone());
            if card.kind == CardKind::Board {
                meant.insert(
                    card.id.clone(),
                    Meant {
                        card: idx,
                        field: MatchField::Body,
                    },
                );
            }
            for entry in entries_of.get(&card.id).map_or(&[][..], Vec::as_slice) {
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
                if field == MatchField::Comment && !comments {
                    // Never embedded: the piece is there, and no vector ranks it.
                    meant.remove(entry);
                } else {
                    meant.insert(entry.clone(), Meant { card: idx, field });
                }
            }
        }
        Ok(Pieces { meant, known })
    }

    /// Which of the comments `ids` are board-change lines at `at`, from the
    /// new format's index of them, so no comment's row is read. `None` from an
    /// old-format file and from storage handed in whole, which keep no such
    /// index: the caller reads every comment's row.
    async fn change_lines_among(
        &self,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<Option<Vec<NodeId>>, WorkError> {
        let Some(file) = &self.file else {
            return Ok(None);
        };
        let lines = file
            .work_change_lines_among_at(&self.scope, ids, at)
            .await
            .map_err(StorageError::from)?;
        Ok(lines)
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
