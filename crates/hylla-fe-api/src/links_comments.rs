//! Comment mode without a card: the comments, questions, answers and outcomes
//! on every card the writer may see whose text holds the typed words.
//!
//! One read of where every card sits says which cards are offered, as card
//! mode reads it. The work graph then finds the entries on those cards whose
//! own text holds the words, best first, until the page is full and one more
//! says whether more follow; only the rows the page shows and the search did
//! not read already are read, in one batch. The list is never counted whole,
//! so a page says no total.

use std::collections::HashMap;

use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use hylla_work::{BoardColumns, EntryWords, Sight, WorkGraph, WorkNode, WorkNodeKind};

use crate::links::{
    CardFilter, LinkCandidate, LinkCandidates, LinkCandidatesRequest, LinksError, declared,
    fill_page, offered_column, page_room,
};

/// The fewest letters a search across the board needs.
const FEWEST: usize = 2;

/// An offered card: its title and whether it is archived.
type Offered = HashMap<NodeId, (Option<String>, bool)>;

/// One page of the entries on every card `sight` sees whose text holds
/// `request.query`, best match first. `query` is the request's, trimmed and
/// lower-cased.
///
/// # Errors
/// [`LinksError::NoCardChosen`] under two letters or digits in the last word
/// typed;
/// [`LinksError::NotAColumn`] for an undeclared `in_column`;
/// [`LinksError::BadCursor`] past the last match; a read failure.
pub(crate) async fn comments_everywhere(
    work: &WorkGraph,
    settings: &SettingsDb,
    request: &LinkCandidatesRequest,
    query: &str,
    sight: &Sight,
    columns: &BoardColumns,
) -> Result<LinkCandidates, LinksError> {
    // The search may ask for the last word as a beginning, and one letter
    // begins nearly every word, so that word is what must be long enough. It
    // is the last run of letters and digits, as the search splits it.
    let last_word = query
        .trim_end_matches(|c: char| !c.is_alphanumeric())
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric())
        .count();
    if last_word < FEWEST {
        return Err(LinksError::NoCardChosen);
    }
    declared(request.in_column.as_ref(), columns)?;
    let at = work.high_water().await?;
    let filter = CardFilter {
        in_column: request.in_column.as_deref(),
        archived: request.archived,
    };
    let offered: Offered = work
        .card_places_at(at)
        .await?
        .into_iter()
        .filter(|place| offered_column(place, sight, filter).is_some())
        .map(|place| (place.id, (place.title, place.archived)))
        .collect();
    // The raw text, so a word followed by a space is asked whole.
    let asked = EntryWords::of(&request.query);
    let start = request.cursor.unwrap_or(0);
    let end = start.saturating_add(u64::from(request.limit));
    let hylla_work::EntriesFound {
        hits: found,
        mut rows,
    } = work
        .entries_found(
            &asked,
            at,
            |card| offered.contains_key(card),
            end.saturating_add(1),
        )
        .await?;
    let matched = found.len() as u64;
    if start > matched || (start == matched && matched > 0) {
        return Err(LinksError::BadCursor {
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
    for node in work.entries_at(&unread, at).await? {
        rows.insert(node.id.clone(), node);
    }
    let items = shown.iter().filter_map(|(id, card)| {
        let (title, archived) = &offered[card];
        Some(candidate(
            rows.get(id)?,
            card,
            title.as_ref(),
            *archived,
            &asked,
        ))
    });
    // Sized with `next` at its widest, so the page only shrinks once the
    // real `next` is known.
    let mut page = LinkCandidates {
        mode: request.mode,
        items: Vec::new(),
        start,
        total: None,
        next: Some(end),
        project: None,
    };
    fill_page(&mut page, items, page_room(settings).await?)?;
    let shown_to = start + page.items.len() as u64;
    page.next = (shown_to < matched).then_some(shown_to);
    Ok(page)
}

/// `node`, on `card`, as the picker offers it.
fn candidate(
    node: &WorkNode,
    card: &NodeId,
    title: Option<&String>,
    archived: bool,
    asked: &EntryWords,
) -> LinkCandidate {
    // As the reader sees it render: a link or a mention is its words.
    // A question's first line is made from its title, any other entry's from
    // its body's first line; a match in that same line is already shown.
    let (first_line, made_from) = match &node.title {
        Some(title) if node.kind == WorkNodeKind::Question => {
            (hylla_work::plain_words(title), None)
        }
        _ => (
            hylla_work::plain_words(node.body.lines().next().unwrap_or_default()),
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
    LinkCandidate::Comment {
        id: node.id.as_str().to_owned(),
        card_id: card.as_str().to_owned(),
        entry: entry_name(node.kind).to_owned(),
        author: node.author.as_str().to_owned(),
        first_line,
        card_title: title.cloned(),
        card_archived: archived,
        matched_line,
    }
}

/// The picker's name for an entry of `kind`.
fn entry_name(kind: WorkNodeKind) -> &'static str {
    match kind {
        WorkNodeKind::Question => "question",
        WorkNodeKind::Answer => "answer",
        WorkNodeKind::Outcome => "outcome",
        _ => "comment",
    }
}
