//! The thread entries across the board whose text holds the typed words, for
//! a picker that links one comment from another card: the words asked, read
//! as the board search reads them, the true hits on the cards offered, and
//! the hit rows.
//!
//! The store walks the keyword index's hits in rank order and keeps those on
//! the cards offered; a hit on a card not offered is dropped unread. The
//! Legacy index also holds each row's stored metadata, so there every hit
//! kept is read and stays only when its own text holds the words.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use futures::TryStreamExt;
use hylla_model::{Node, NodeId, Snapshot};
use hylla_storage::{BoardFormat, WorkEntryWalk};

use super::{Asked, words};
use crate::{WorkError, WorkGraph, WorkNode};

/// The entries a search across the board found on the cards offered.
#[derive(Debug, Default)]
pub struct EntriesFound {
    /// Each true hit and the card it is on, best match first.
    pub hits: Vec<(NodeId, NodeId)>,
    /// The hit rows read on the way, by id; a caller reads only the others.
    pub rows: HashMap<NodeId, WorkNode>,
}

/// The words a picker query asks for, read as a keyword board search reads
/// them: a query of one word, while nothing follows it, is the start of a
/// word; every word of a longer query is whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryWords(Asked);

impl EntryWords {
    /// The words `text` asks for.
    #[must_use]
    pub fn of(text: &str) -> Self {
        Self(Asked::of(text))
    }

    /// Whether `text` asks for no word at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.whole.is_empty() && self.0.prefix.is_none()
    }

    /// Whether the ask is worth a search across the board: some word asked
    /// has `fewest` characters or more, and so has a lone word when it is
    /// still being typed. A shorter beginning starts nearly every word, and
    /// on the old format the index names every line break for a lone `n`.
    #[must_use]
    pub fn reaches(&self, fewest: usize) -> bool {
        let long = |word: &str| word.chars().count() >= fewest;
        let typed = self.0.prefix.as_deref();
        typed.is_none_or(long)
            && self
                .0
                .whole
                .iter()
                .map(String::as_str)
                .chain(typed)
                .any(long)
    }

    /// Whether `text` holds every whole word asked and a word the one typed
    /// in part begins.
    #[must_use]
    pub fn held_by(&self, text: &str) -> bool {
        let held = words(text);
        self.0.whole.iter().all(|w| held.contains(w))
            && self
                .0
                .prefix
                .as_ref()
                .is_none_or(|p| held.iter().any(|w| w.starts_with(p.as_str())))
    }

    /// Whether `line` holds any one word asked, or a word the one typed in
    /// part begins.
    #[must_use]
    pub fn touches(&self, line: &str) -> bool {
        words(line).iter().any(|w| {
            self.0.whole.contains(w)
                || self
                    .0
                    .prefix
                    .as_ref()
                    .is_some_and(|p| w.starts_with(p.as_str()))
        })
    }
}

impl WorkGraph {
    /// The thread entries at `at` whose own text holds `asked`, on the cards
    /// in `offered`, best match first, until `want` are found or the index
    /// has no more; with the rows read on the way. A hit on a card not offered
    /// is dropped unread.
    ///
    /// # Errors
    /// A row that cannot be read as a work node, storage failure, or a pin
    /// the index can no longer answer.
    pub async fn entries_found(
        &self,
        asked: &EntryWords,
        at: Snapshot,
        offered: &Arc<HashSet<NodeId>>,
        want: u64,
    ) -> Result<EntriesFound, WorkError> {
        let mut found = EntriesFound::default();
        let mut walked = 0;
        // One walk finds the page on a Compact board, however few of the hits
        // are on the cards offered: the store ranks once and walks as deep as
        // it must. On a Legacy board the text check below may drop hits the
        // walk kept, and each further walk ranks every hit anew. So a further
        // walk asks for eight times the last one's hits, at least: the walks
        // stay few when most hits kept are dropped, as when a word is held
        // only by a stored key and the text is beyond ASCII.
        let mut ask: u32 = 0;
        loop {
            let lacking = want.saturating_sub(found.hits.len() as u64);
            if lacking == 0 {
                break;
            }
            ask = u32::try_from(lacking)
                .unwrap_or(u32::MAX)
                .max(ask.saturating_mul(8));
            let walk = self.entry_walk_at(asked, at, offered, ask, walked).await?;
            // Every hit of a walk that leaves `found` short was read below,
            // so the next walk may pass them all.
            walked += walk.walked;
            let on_offered: Vec<(NodeId, NodeId)> = walk
                .hits
                .into_iter()
                .map(|hit| (hit.id, hit.card))
                .collect();
            match self.format() {
                BoardFormat::Legacy => {
                    self.keep_legacy_hits_on_own_text(asked, at, on_offered, want, &mut found)
                        .await?;
                }
                BoardFormat::Compact => found.hits.extend(on_offered),
                BoardFormat::Lean => return Err(crate::lean_not_built("the entry search")),
            }
            if walk.ended {
                break;
            }
        }
        Ok(found)
    }

    /// Legacy board files only: the index there holds each row's stored
    /// metadata and its board-change lines, so each hit's row is read and kept
    /// only when its own text holds the words and it is no board-change line.
    /// The hits are read best first, as many at a time as `found` still lacks
    /// of `want`, and no more once it holds `want`.
    async fn keep_legacy_hits_on_own_text(
        &self,
        asked: &EntryWords,
        at: Snapshot,
        hits: Vec<(NodeId, NodeId)>,
        want: u64,
        found: &mut EntriesFound,
    ) -> Result<(), WorkError> {
        let mut hits = hits.as_slice();
        while !hits.is_empty() {
            let lacking = want.saturating_sub(found.hits.len() as u64);
            if lacking == 0 {
                break;
            }
            let (part, rest) =
                hits.split_at(usize::try_from(lacking).map_or(hits.len(), |n| n.min(hits.len())));
            hits = rest;
            let ids: Vec<NodeId> = part.iter().map(|(id, _)| id.clone()).collect();
            let mut read: HashMap<NodeId, WorkNode> = self
                .entries_at(&ids, at)
                .await?
                .into_iter()
                .map(|node| (node.id.clone(), node))
                .collect();
            for (id, card) in part {
                let Some(node) = read.remove(id) else {
                    continue;
                };
                // The text as the Compact index holds it: a question's title,
                // a blank line, and the body.
                let text = match &node.title {
                    Some(title) => format!("{title}\n\n{}", node.body),
                    None => node.body.clone(),
                };
                if !node.is_board_change() && asked.held_by(&text) {
                    found.rows.insert(id.clone(), node);
                    found.hits.push((id.clone(), card.clone()));
                }
            }
        }
        Ok(())
    }

    /// One walk of the thread entries at `at` whose indexed text holds
    /// `asked`, best match first: it passes the first `skip` index hits and
    /// keeps `want` on the cards in `offered`, each with its card. On a Legacy
    /// board a hit may hold a word only in its stored metadata.
    ///
    /// # Errors
    /// Storage failure, or a pin the index can no longer answer.
    async fn entry_walk_at(
        &self,
        asked: &EntryWords,
        at: Snapshot,
        offered: &Arc<HashSet<NodeId>>,
        want: u32,
        skip: u64,
    ) -> Result<WorkEntryWalk, WorkError> {
        let whole: Vec<String> = asked.0.whole.iter().cloned().collect();
        Ok(self
            .storage
            .work_entry_hits(
                &self.scope,
                &whole,
                asked.0.prefix.as_deref(),
                at,
                Arc::clone(offered),
                want,
                skip,
            )
            .await?)
    }

    /// The rows of `ids` open at `at`, in the order of `ids`, read in one
    /// batch; an id with no row there is left out.
    ///
    /// # Errors
    /// A row that cannot be read as a work node, or storage failure.
    pub async fn entries_at(
        &self,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<WorkNode>, WorkError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, ids, at)
            .try_collect()
            .await?;
        let mut by_id = HashMap::with_capacity(rows.len());
        for row in &rows {
            let node = crate::decode(row)?;
            by_id.insert(node.id.clone(), node);
        }
        Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lone_word_typed_is_a_beginning_and_several_words_are_whole() {
        let asked = EntryWords::of("pl");
        assert!(asked.held_by("The plan is ready."));
        assert!(!asked.held_by("The set."));
        assert!(asked.touches("a plan"));
        assert!(!asked.touches("nothing here"));
        let several = EntryWords::of("ready pl");
        assert!(!several.held_by("The plan is ready."));
        assert!(several.held_by("Ready, pl."));
        assert!(several.touches("ready now"));
        assert!(!several.touches("a plan"));
        assert!(EntryWords::of(" -- ").is_empty());
        assert!(!EntryWords::of("pl").is_empty());
    }
}
