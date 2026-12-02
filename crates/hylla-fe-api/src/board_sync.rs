//! The board as changes since a point, for a reader that keeps its own copy
//! and loads the rest when it is opened: the phone, and the desktop's own
//! board view. Only what changed after the reader's `since` is read out, so a
//! board nobody changed costs a few fingerprints, and a card's thread texts
//! travel only when the reader opens that card (`kanban_card`).
//!
//! `since` and `at` are `work.db` write numbers, the same numbers a card's
//! `updated_seq` and `touched_seq` carry. Every read here is pinned at one
//! write, `at`: a write landing during the read is above it and arrives on
//! the next ask, so nothing is missed and a change may arrive twice, never
//! half. The desktop is the only truth: an answer carries a digest of the
//! whole board, and a reader whose copy does not match it reads the board
//! whole rather than trust its copy.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::{NodeId, Snapshot};
use hylla_settings::SettingsDb;
use hylla_work::{Author, BoardChange, Sight, WorkGraph, WorkNodeKind};
use serde::Deserialize as _;

use crate::dto::{
    BoardSyncDecl, KanbanArchivedPage, KanbanBoardChanges, KanbanBoardHeld, KanbanBoardLooks,
    KanbanBoardPeople, KanbanBoardSinceRequest, KanbanCard, KanbanEntry, KanbanFreeCard,
    KanbanQuestion, KanbanRun,
};
use crate::work_board::{
    BoardEntry, BoardPeople, BoardView, KanbanBoardError, board_looks, board_people,
    columns_fingerprint, declared_columns, default_recipients, looks_fingerprint,
    names_fingerprint, write_number,
};

/// The snapshot a write number names; a negative one names none.
fn snapshot_of(write: i64) -> Result<Snapshot, KanbanBoardError> {
    Snapshot::committed(write).map_err(|_| KanbanBoardError::BadSince { since: write })
}

fn fingerprint(hash: u64) -> String {
    format!("{hash:016x}")
}

/// The fingerprint of a board's cards: FNV-1a 64 over each `(id, seq)` in id
/// order, the id's bytes then a 0 byte, the seq in decimal then a 0 byte, as
/// 16 lower-case hex digits. Every reader computes it the same way over its
/// own copy (`app/src/lib/boardSync.ts`), so equal digests mean equal boards.
#[must_use]
pub fn board_digest<'a>(cards: impl IntoIterator<Item = (&'a str, i64)>) -> String {
    let mut pairs: Vec<(&str, i64)> = cards.into_iter().collect();
    pairs.sort_unstable();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes.iter().chain(&[0]) {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for (id, seq) in pairs {
        feed(id.as_bytes());
        feed(seq.to_string().as_bytes());
    }
    fingerprint(hash)
}

/// Every entry of a thread with its text left out; ids, kinds, authors,
/// files and receipts stay, so counts, writers and unseen marks still read
/// right.
fn withhold_entries(entries: &mut [KanbanEntry]) {
    for entry in entries {
        entry.body.clear();
    }
}

fn withhold_questions(questions: &mut [KanbanQuestion]) {
    for question in questions {
        question.body.clear();
        withhold_entries(&mut question.answers);
    }
}

/// Whether a history line adds at least one name to the card's recipients,
/// read from its typed change, never from its words.
fn adds_a_recipient(entry: &KanbanEntry) -> bool {
    entry
        .change
        .as_ref()
        .and_then(|change| BoardChange::deserialize(change).ok())
        .is_some_and(
            |change| matches!(change, BoardChange::Recipients { added, .. } if !added.is_empty()),
        )
}

/// The history a listed card keeps: only each line that adds someone as a
/// recipient, its text withheld as a thread entry's is. Such a line can be
/// the only trace that a card now goes to someone, and the board must show
/// that card as new to them; no count or mark reads any other history line,
/// and the card read whole carries them all.
fn withhold_history(history: &mut Vec<KanbanEntry>) {
    history.retain(adds_a_recipient);
    withhold_entries(history);
}

/// A card as the board lists it: its thread's texts left out, and its history
/// cut to what [`withhold_history`] keeps.
pub(crate) fn withhold_free(card: &mut KanbanFreeCard) {
    withhold_entries(&mut card.comments);
    withhold_entries(&mut card.outcomes);
    withhold_questions(&mut card.questions);
    withhold_history(&mut card.history);
    card.thread_held = false;
}

/// As [`withhold_free`].
pub(crate) fn withhold_run(card: &mut KanbanCard) {
    withhold_entries(&mut card.comments);
    withhold_entries(&mut card.outcomes);
    withhold_questions(&mut card.questions);
    withhold_history(&mut card.history);
    card.thread_held = false;
}

/// The runs' fingerprint: every run by id, run id and workflow.
fn runs_fingerprint(runs: &[KanbanRun]) -> String {
    let names: Vec<String> = runs
        .iter()
        .map(|r| format!("{}\u{1}{}\u{1}{}", r.id, r.run_id, r.workflow))
        .collect();
    fingerprint(names_fingerprint(&names))
}

/// Who the pickers offer, fingerprinted: each list tagged by what it is, so
/// a name moving from one list to another moves the print.
fn people_fingerprint(people: &BoardPeople) -> u64 {
    let names: Vec<String> = people
        .participants
        .iter()
        .map(|n| format!("participant\u{1}{n}"))
        .chain(people.sessions.iter().map(|n| format!("session\u{1}{n}")))
        .chain(
            people
                .aliases
                .iter()
                .map(|(alias, to)| format!("alias\u{1}{alias}\u{1}{to}")),
        )
        .collect();
    names_fingerprint(&names)
}

/// Which `work.db` a view reads: the first version id of the earliest card it
/// ever held. Rows are never removed, only closed, so this never changes for
/// one store, and another store (a new data dir) has another. Empty while no
/// card was ever made.
fn store_id(view: &BoardView) -> String {
    view.created
        .values()
        .min_by_key(|first| {
            (
                first.window.snapshot_start,
                first.node.id.as_str().to_owned(),
            )
        })
        .map(|first| first.node.uuid.to_string())
        .unwrap_or_default()
}

/// Everything on the board that changed after `request.since`: the cards on
/// the board touched since, with their threads' texts left out; the cards
/// archived or deleted since, by id; and each declaration whose fingerprint
/// differs from the one the reader holds. Nothing is capped: every change is
/// in the answer, which the phone link splits when it is large.
///
/// A `since` of 0, one past this store's latest write (a store restored from
/// an older copy), or one from another store is answered whole, `since` 0.
///
/// Whom the pickers offer is read by the board-name locks in `sessions`, as
/// [`crate::work_board::kanban_board`] reads it.
///
/// # Errors
/// A negative `since`, or as [`crate::work_board::kanban_board`].
pub async fn kanban_board_since(
    work: &WorkGraph,
    settings: &SettingsDb,
    sessions: Option<&std::path::Path>,
    person: Option<&Author>,
    request: &KanbanBoardSinceRequest,
) -> Result<KanbanBoardChanges, KanbanBoardError> {
    snapshot_of(request.since)?;
    let mut view = BoardView::read_now(work, settings).await?;
    // A card a decision is ahead on reads differently from the copy the
    // reader holds, though `work.db` did not change it: it travels until its
    // answer lands, which then moves its seq.
    let ahead = view.ahead.cards();
    let at = view.head.at();
    let store = store_id(&view);
    let whole = request.since == 0
        || request.since > write_number(at)
        || request.store_id.as_deref() != Some(store.as_str());
    let since_write = if whole { 0 } else { request.since };
    let since = snapshot_of(since_write)?;
    // A reader answered whole drops its declarations too, so it gets all.
    let nothing_held = KanbanBoardHeld::default();
    let held = if whole { &nothing_held } else { &request.held };

    let touched_now = std::sync::Arc::clone(&view.touched);
    let reached: Vec<NodeId> = touched_now
        .iter()
        .filter(|(id, touched)| **touched > since || ahead.contains(*id))
        .map(|(id, _)| id.clone())
        .collect();
    view.head
        .prepare_card_question_words(&Sight::person(), &reached)
        .await?;
    let mut cards = Vec::new();
    let mut free_cards = Vec::new();
    let mut archived = Vec::new();
    let mut archived_count = 0;
    let mut open = BTreeSet::new();
    let mut on_board: Vec<(NodeId, i64)> = Vec::new();
    let names = settings.board_names().await?;
    for (id, &touched) in touched_now.iter() {
        let id = id.clone();
        open.insert(id.clone());
        let held_archived = view.head.node_ref(&id)?.archived;
        if !held_archived {
            on_board.push((id.clone(), write_number(touched)));
        }
        if touched <= since && !ahead.contains(&id) {
            // Counted without being built: an unchanged card costs a
            // lookup and nothing more.
            if held_archived {
                archived_count += 1;
            }
            continue;
        }
        match view.entry(&id).await? {
            Some(BoardEntry::Run(mut card)) => {
                withhold_run(&mut card);
                crate::work_board::settings_requests_now(work, settings, &mut card.questions)
                    .await?;
                crate::work_board::name_tagged_run(&mut card, &names);
                cards.push(card);
            }
            Some(BoardEntry::Free(mut card)) => {
                withhold_free(&mut card);
                crate::work_board::settings_requests_now(work, settings, &mut card.questions)
                    .await?;
                crate::work_board::name_tagged_free(&mut card, &names);
                free_cards.push(card);
            }
            Some(BoardEntry::Archived(card)) => {
                archived_count += 1;
                // A reader answered whole holds nothing to take off; one sent
                // it already because a decision is ahead on it holds it off.
                if !whole && touched > since {
                    archived.push(card.id);
                }
            }
            None => {}
        }
    }
    // A reader answered whole has nothing to remove, and the cards deleted
    // over the board's whole life are no news to it.
    let removed: Vec<String> = if whole {
        Vec::new()
    } else {
        work.closed_since(WorkNodeKind::Card, since, at)
            .await?
            .into_iter()
            .filter(|id| !open.contains(id))
            .map(|id| id.as_str().to_owned())
            .collect()
    };
    cards.sort_by(|a, b| (&a.run_id, &a.step_key).cmp(&(&b.run_id, &b.step_key)));
    free_cards.sort_by(|a, b| a.id.cmp(&b.id));
    let ids_digest = board_digest(on_board.iter().map(|(id, seq)| (id.as_str(), *seq)));

    let mut columns = declared_columns(settings).await?;
    let columns_now = fingerprint(columns_fingerprint(&columns));
    let mut orders = BTreeMap::new();
    let mut orders_now = BTreeMap::new();
    for column in &mut columns {
        let order: Vec<String> = view
            .order
            .columns
            .get(&column.name)
            .map(|ids| ids.iter().map(|id| id.as_str().to_owned()).collect())
            .unwrap_or_default();
        let print = fingerprint(names_fingerprint(&order));
        if held.orders.get(&column.name) != Some(&print) {
            orders.insert(column.name.clone(), order);
        }
        orders_now.insert(column.name.clone(), print);
        // The order travels in `orders` alone, so a reorder never resends
        // the columns.
        column.order = Vec::new();
    }
    let mut runs: Vec<KanbanRun> = view.runs.into_values().map(|(_, run)| run).collect();
    runs.sort_by(|a, b| a.run_id.cmp(&b.run_id));
    let runs_now = runs_fingerprint(&runs);
    let recipients = default_recipients(settings).await?;
    let recipients_now = fingerprint(names_fingerprint(&recipients));
    let looks = board_looks(settings).await?;
    let looks_now = fingerprint(looks_fingerprint(&looks));
    let people = board_people(settings, sessions).await?;
    let people_now = fingerprint(people_fingerprint(&people));

    let differs = |held: &Option<String>, now: &String| held.as_ref() != Some(now);
    Ok(KanbanBoardChanges {
        at: write_number(at),
        since: since_write,
        store_id: store,
        ids_digest,
        open_count: on_board.len(),
        person: person.map(|p| p.as_str().to_owned()),
        cards,
        free_cards,
        removed,
        archived,
        archived_count,
        columns: differs(&held.columns, &columns_now).then_some(columns),
        orders,
        runs: differs(&held.runs, &runs_now).then_some(runs),
        recipients_default: differs(&held.recipients, &recipients_now).then_some(recipients),
        looks: differs(&held.looks, &looks_now).then_some(KanbanBoardLooks {
            archived_lane_shown: looks.archived_lane_shown,
            sub_cards_separate: looks.sub_cards_separate,
            card_kinds: looks.card_kinds,
            entry_labels: looks.entry_labels,
            colours: looks.colours,
        }),
        people: differs(&held.people, &people_now).then_some(KanbanBoardPeople {
            participants: people.participants,
            sessions: people.sessions,
            aliases: people.aliases,
        }),
        held: KanbanBoardHeld {
            columns: Some(columns_now),
            orders: orders_now,
            runs: Some(runs_now),
            recipients: Some(recipients_now),
            looks: Some(looks_now),
            people: Some(people_now),
        },
    })
}

/// How a board view keeps up, as `board.sync` declares it.
///
/// # Errors
/// [`KanbanBoardError::BoardSyncUndeclared`] when no row says, or a row that
/// does not read.
pub async fn board_sync_decl(settings: &SettingsDb) -> Result<BoardSyncDecl, KanbanBoardError> {
    let declared = settings
        .board_sync()
        .await?
        .ok_or(KanbanBoardError::BoardSyncUndeclared)?;
    Ok(BoardSyncDecl {
        mark_poll_ms: declared.mark_poll_ms.get(),
        archived_page_bytes: declared.archived_page_bytes.get(),
        comment_timeout_ms: declared.comment_timeout_ms.get(),
    })
}

/// Where a page of the Archived lane starts: after the card archived at write
/// `archived_at` with id `id`, in the lane's order.
fn parse_cursor(cursor: &str) -> Result<(i64, String), KanbanBoardError> {
    let bad = || KanbanBoardError::BadCursor {
        cursor: cursor.to_owned(),
    };
    let (at, id) = cursor.split_once(':').ok_or_else(bad)?;
    Ok((at.parse().map_err(|_| bad())?, id.to_owned()))
}

/// One page of the Archived lane, most recently archived first, after
/// `cursor` (`None` for the first page), as large as `board.sync` declares.
///
/// # Errors
/// As [`board_sync_decl`] and [`kanban_archived_page`].
pub async fn kanban_archived(
    work: &WorkGraph,
    settings: &SettingsDb,
    cursor: Option<&str>,
) -> Result<KanbanArchivedPage, KanbanBoardError> {
    let budget = board_sync_decl(settings).await?.archived_page_bytes;
    // A budget past what this machine can address is no budget at all.
    let budget = usize::try_from(budget).unwrap_or(usize::MAX);
    kanban_archived_page(work, settings, cursor, budget).await
}

/// One page of the Archived lane, most recently archived first, after
/// `cursor` (`None` for the first page). Cards are added while the page's
/// JSON stays within `budget_bytes`, and a page always holds at least one
/// card, so no card is ever too large to read. `next` says where the next
/// page starts and `total` how many cards the lane holds, so a reader always
/// knows what it has not read yet.
///
/// Every card reads as the board shows it: a settings request `settings.db`
/// has decided reads decided ([`BoardView::read_now`]), and an open one says
/// what each setting holds now.
///
/// # Errors
/// A cursor this read did not write, or as [`crate::work_board::kanban_board`].
pub async fn kanban_archived_page(
    work: &WorkGraph,
    settings: &SettingsDb,
    cursor: Option<&str>,
    budget_bytes: usize,
) -> Result<KanbanArchivedPage, KanbanBoardError> {
    let after = cursor.map(parse_cursor).transpose()?;
    let view = BoardView::read_now(work, settings).await?;
    let at = write_number(view.head.at());
    let lane = &view.order.archived;
    let key_of = |id: &NodeId| -> Result<(i64, String), KanbanBoardError> {
        Ok((
            view.head.version(id)?.window.snapshot_start.value(),
            id.as_str().to_owned(),
        ))
    };
    // The lane's order: newest archive first, then id.
    let comes_after = |key: &(i64, String), after: &(i64, String)| {
        key.0 < after.0 || (key.0 == after.0 && key.1 > after.1)
    };
    let mut cards: Vec<KanbanFreeCard> = Vec::new();
    let mut used = 0usize;
    let mut last_key = None;
    let mut next = None;
    for id in lane {
        let key = key_of(id)?;
        if after
            .as_ref()
            .is_some_and(|after| !comes_after(&key, after))
        {
            continue;
        }
        let Some(BoardEntry::Archived(mut card)) = view.entry(id).await? else {
            continue;
        };
        crate::work_board::settings_requests_now(work, settings, &mut card.questions).await?;
        withhold_free(&mut card);
        let size = serde_json::to_vec(&card)
            .map_err(|e| KanbanBoardError::Corrupt {
                id: card.id.clone(),
                reason: format!("card does not serialise: {e}"),
            })?
            .len();
        if !cards.is_empty() && used + size > budget_bytes {
            next = last_key.map(|(start, id): (i64, String)| format!("{start}:{id}"));
            break;
        }
        used += size;
        cards.push(card);
        last_key = Some(key);
    }
    Ok(KanbanArchivedPage {
        at,
        cards,
        next,
        total: lane.len(),
    })
}

#[cfg(test)]
#[path = "board_sync_tests.rs"]
mod tests;
