//! Comment mode without a card: the comments, questions, answers and outcomes
//! on every card the writer may see whose text holds the typed words.
//!
//! One read of where every card sits says which cards are offered, as card
//! mode reads it. The work graph then finds one page of the entries on those
//! cards whose own text holds the words; this file shapes it for the picker.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use hylla_work::{
    BoardColumns, EntryAsk, EntryPageError, EntryShown, Sight, WorkGraph, WorkNodeKind,
};

use crate::links::{
    CardFilter, LinkCandidate, LinkCandidates, LinkCandidatesRequest, LinksError, declared,
    fill_page, offered_column, page_room,
};

/// An offered card: its title and whether it is archived.
type Offered = HashMap<NodeId, (Option<String>, bool)>;

/// One page of the entries on every card `sight` sees whose text holds
/// `request.query`, best match first.
///
/// # Errors
/// [`LinksError::NoCardChosen`] when no word asked has two characters, or
/// the word still being typed has fewer;
/// [`LinksError::NotAColumn`] for an undeclared `in_column`;
/// [`LinksError::BadCursor`] past the last match; a read failure.
pub(crate) async fn comments_everywhere(
    work: &WorkGraph,
    settings: &SettingsDb,
    request: &LinkCandidatesRequest,
    sight: &Sight,
    columns: &BoardColumns,
) -> Result<LinkCandidates, LinksError> {
    let Some(asked) = EntryAsk::of(&request.query) else {
        return Err(LinksError::NoCardChosen);
    };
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
    // The store walks the hits against the cards offered, so it is handed
    // their ids: at most the board's cards.
    let offered_ids: Arc<HashSet<NodeId>> = Arc::new(offered.keys().cloned().collect());
    let found = work
        .entry_page(&asked, at, &offered_ids, request.cursor, request.limit)
        .await
        .map_err(|refused| match refused {
            EntryPageError::PastTheEnd { cursor, total } => LinksError::BadCursor { cursor, total },
            EntryPageError::Work(failed) => LinksError::Work(failed),
        })?;
    let items = found.shown.iter().map(|shown| {
        let (title, archived) = &offered[&shown.card];
        candidate(shown, title.as_ref(), *archived)
    });
    // Sized with `next` at its widest, so the page only shrinks once the
    // real `next` is known.
    let mut page = LinkCandidates {
        mode: request.mode,
        items: Vec::new(),
        start: found.start(),
        total: None,
        next: Some(found.widest_next()),
        project: None,
    };
    fill_page(&mut page, items, page_room(settings).await?)?;
    page.next = found.next_after(page.items.len());
    Ok(page)
}

/// `shown` as the picker offers it.
fn candidate(shown: &EntryShown, title: Option<&String>, archived: bool) -> LinkCandidate {
    LinkCandidate::Comment {
        id: shown.node.id.as_str().to_owned(),
        card_id: shown.card.as_str().to_owned(),
        entry: entry_name(shown.node.kind).to_owned(),
        author: shown.node.author.as_str().to_owned(),
        first_line: shown.first_line.clone(),
        card_title: title.cloned(),
        card_archived: archived,
        matched_line: shown.matched_line.clone(),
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
