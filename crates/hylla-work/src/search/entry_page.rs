//! One page of the thread entries across the board whose text holds the typed
//! words, for a picker that links one comment from another card.
//!
//! The work graph finds the entries on the cards offered, best first, until
//! the page is full and one more says whether more follow. Only the rows the
//! page shows and the search did not read already are read, in one batch. The
//! list is never counted whole, so a page says no total.

use std::collections::HashSet;
use std::sync::Arc;

use hylla_model::{NodeId, Snapshot};

use super::EntryWords;
use crate::{WorkError, WorkGraph, WorkNode, WorkNodeKind};

/// The fewest characters of a word that a search across the board needs.
const FEWEST: usize = 2;

/// The words of a picker query, long enough to search the board for. It is
/// made only by [`EntryAsk::of`], so a page is never asked for less.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryAsk(EntryWords);

impl EntryAsk {
    /// The ask of `text`, the raw query, so a word followed by a space is
    /// asked whole. `None` when no word asked has two characters, or the word
    /// still being typed has fewer.
    #[must_use]
    pub fn of(text: &str) -> Option<Self> {
        let words = EntryWords::of(text);
        words.reaches(FEWEST).then_some(Self(words))
    }
}

/// One entry a page shows.
#[derive(Debug)]
pub struct EntryShown {
    /// The entry's row.
    pub node: WorkNode,
    /// The card it is on.
    pub card: NodeId,
    /// Its first line as the reader sees it render: a link or a mention is
    /// its words. A question's is made from its title, any other entry's
    /// from its body's first line.
    pub first_line: String,
    /// The first line of its body that holds a word asked, unless the first
    /// line shown is made from that same line.
    pub matched_line: Option<String>,
}

/// One page of the entries found.
#[derive(Debug)]
pub struct EntryPage {
    /// The entries, best match first.
    pub shown: Vec<EntryShown>,
    start: u64,
    end: u64,
    matched: u64,
}

impl EntryPage {
    /// Where this page starts in the list.
    #[must_use]
    pub fn start(&self) -> u64 {
        self.start
    }

    /// Where the next page starts when this one is shown whole: the widest a
    /// cursor to it can be.
    #[must_use]
    pub fn widest_next(&self) -> u64 {
        self.end
    }

    /// Where the next page starts when only the first `kept` entries of this
    /// one are shown; `None` when none follow them.
    #[must_use]
    pub fn next_after(&self, kept: usize) -> Option<u64> {
        let shown_to = self.start + kept as u64;
        (shown_to < self.matched).then_some(shown_to)
    }
}

/// Why a page of entries was not read.
#[derive(Debug, thiserror::Error)]
pub enum EntryPageError {
    /// The cursor is past the last match.
    #[error("{cursor} is past the last of the {total} candidates")]
    PastTheEnd {
        /// The cursor asked for.
        cursor: u64,
        /// How many entries matched.
        total: u64,
    },
    /// The work graph could not be read.
    #[error(transparent)]
    Work(#[from] WorkError),
}

impl WorkGraph {
    /// The page of `limit` entries from `cursor` on, of the entries on the
    /// cards `offered` holds whose text holds `asked`, as of `at`.
    ///
    /// # Errors
    /// [`EntryPageError::PastTheEnd`] for a cursor past the last match; a
    /// read failure.
    pub async fn entry_page(
        &self,
        asked: &EntryAsk,
        at: Snapshot,
        offered: &Arc<HashSet<NodeId>>,
        cursor: Option<u64>,
        limit: u32,
    ) -> Result<EntryPage, EntryPageError> {
        let asked = &asked.0;
        let start = cursor.unwrap_or(0);
        let end = start.saturating_add(u64::from(limit));
        let super::EntriesFound {
            hits: found,
            mut rows,
        } = self
            .entries_found(asked, at, offered, end.saturating_add(1))
            .await?;
        let matched = found.len() as u64;
        if start > matched || (start == matched && matched > 0) {
            return Err(EntryPageError::PastTheEnd {
                cursor: start,
                total: matched,
            });
        }
        let shown = &found[usize::try_from(start).unwrap_or(usize::MAX)
            ..usize::try_from(end.min(matched)).unwrap_or(usize::MAX)];
        let unread: Vec<NodeId> = shown
            .iter()
            .filter(|(id, _)| !rows.contains_key(id))
            .map(|(id, _)| id.clone())
            .collect();
        for node in self.entries_at(&unread, at).await? {
            rows.insert(node.id.clone(), node);
        }
        let shown = shown
            .iter()
            .filter_map(|(id, card)| Some(entry_shown(rows.get(id)?.clone(), card.clone(), asked)))
            .collect();
        Ok(EntryPage {
            shown,
            start,
            end,
            matched,
        })
    }
}

/// `node`, on `card`, with the lines a picker shows for it.
fn entry_shown(node: WorkNode, card: NodeId, asked: &EntryWords) -> EntryShown {
    // A match in the line the first line is made from is already shown.
    let (first_line, made_from) = match &node.title {
        Some(title) if node.kind == WorkNodeKind::Question => (crate::plain_words(title), None),
        _ => (
            crate::plain_words(node.body.lines().next().unwrap_or_default()),
            Some(0),
        ),
    };
    let matched_line = node
        .body
        .lines()
        .enumerate()
        .find(|(_, line)| asked.touches(line))
        .filter(|(at, _)| Some(*at) != made_from)
        .map(|(_, line)| line.to_owned());
    EntryShown {
        node,
        card,
        first_line,
        matched_line,
    }
}
