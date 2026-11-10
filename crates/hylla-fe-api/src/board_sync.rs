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
use hylla_work::{Author, WorkGraph, WorkNodeKind};

use crate::dto::{
    BoardSyncDecl, KanbanArchivedPage, KanbanBoardChanges, KanbanBoardHeld, KanbanBoardLooks,
    KanbanBoardPeople, KanbanBoardSinceRequest, KanbanCard, KanbanEntry, KanbanFreeCard,
    KanbanQuestion, KanbanRun,
};
use crate::work_board::{
    BoardEntry, BoardFacts, BoardPeople, KanbanBoardError, board_looks, board_people,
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

pub(crate) fn withhold_free(card: &mut KanbanFreeCard) {
    withhold_entries(&mut card.comments);
    withhold_entries(&mut card.outcomes);
    withhold_questions(&mut card.questions);
    card.thread_held = false;
}

pub(crate) fn withhold_run(card: &mut KanbanCard) {
    withhold_entries(&mut card.comments);
    withhold_entries(&mut card.outcomes);
    withhold_questions(&mut card.questions);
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

/// Everything on the board that changed after `request.since`: the cards on
/// the board touched since, with their threads' texts left out; the cards
/// archived or deleted since, by id; and each declaration whose fingerprint
/// differs from the one the reader holds. Nothing is capped: every change is
/// in the answer, which the phone link splits when it is large.
///
/// A `since` of 0, one past this store's latest write (a store restored from
/// an older copy), or one from another store is answered whole, `since` 0.
///
/// # Errors
/// A negative `since`, or as [`crate::work_board::kanban_board`].
pub async fn kanban_board_since(
    work: &WorkGraph,
    settings: &SettingsDb,
    person: Option<&Author>,
    request: &KanbanBoardSinceRequest,
) -> Result<KanbanBoardChanges, KanbanBoardError> {
    kanban_board_since_observed(work, settings, person, request, || {}).await
}

async fn kanban_board_since_observed(
    work: &WorkGraph,
    settings: &SettingsDb,
    person: Option<&Author>,
    request: &KanbanBoardSinceRequest,
    mut identity_discovery: impl FnMut(),
) -> Result<KanbanBoardChanges, KanbanBoardError> {
    let diagnostics = work.read_diagnostics();
    let _total_phase = diagnostics
        .as_ref()
        .and_then(|d| d.phase("kanban_board_since_total"));
    let facts_phase = diagnostics.as_ref().and_then(|d| d.phase("board_read_now"));
    snapshot_of(request.since)?;
    // Every card's compact facts, never every thread: a poll that finds a few
    // cards changed reads those cards' threads and nothing else's.
    let board = BoardFacts::read_now(work, settings).await?;
    drop(facts_phase);
    let selection_phase = diagnostics
        .as_ref()
        .and_then(|d| d.phase("board_select_and_store_identity"));
    // A card a decision is ahead on reads differently from the copy the
    // reader holds, though `work.db` did not change it: it travels until its
    // answer lands, which then moves its seq.
    let ahead = board.ahead.cards();
    let at = board.at;
    let store = board.store_id(work).await?;
    let whole = request.since == 0
        || request.since > write_number(at)
        || request.store_id.as_deref() != Some(store.as_str());
    let since_write = if whole { 0 } else { request.since };
    let since = snapshot_of(since_write)?;
    // A reader answered whole drops its declarations too, so it gets all.
    let nothing_held = KanbanBoardHeld::default();
    let held = if whole { &nothing_held } else { &request.held };

    // Answered whole, every card travels and carries its own seq; otherwise
    // each card's seq is read from its thread's shape, without its text.
    let touched = if whole {
        BTreeMap::new()
    } else {
        work.cards_touched_at(&board.facts, at).await?
    };
    let touched_of = |id: &NodeId| -> Result<Snapshot, KanbanBoardError> {
        touched
            .get(id)
            .copied()
            .ok_or_else(|| KanbanBoardError::Corrupt {
                id: id.as_str().to_owned(),
                reason: "card at the pin has no touched seq".to_owned(),
            })
    };
    let mut reached = Vec::new();
    let mut archived = Vec::new();
    let mut archived_count = 0;
    let mut open = BTreeSet::new();
    let mut on_board: Vec<(NodeId, i64)> = Vec::new();
    for fact in &board.facts {
        open.insert(fact.id.clone());
        let changed = whole || touched_of(&fact.id)? > since || ahead.contains(&fact.id);
        // An archived card off any run is only counted, and named when it left
        // since the reader's copy: its thread is read when its lane is opened.
        if fact.archived && fact.column.is_some() {
            archived_count += 1;
            // A reader answered whole holds nothing to take off; one sent it
            // already because a decision is ahead on it holds it off.
            if !whole && touched_of(&fact.id)? > since {
                archived.push(fact.id.as_str().to_owned());
            }
            continue;
        }
        if changed {
            reached.push(fact);
        } else if fact.archived {
            archived_count += 1;
        } else {
            on_board.push((fact.id.clone(), write_number(touched_of(&fact.id)?)));
        }
    }
    let mut cards = Vec::new();
    let mut free_cards = Vec::new();
    let names = settings.board_names().await?;
    drop(selection_phase);
    let entries = board.entries(work, &reached).await?;
    let finishing_phase = diagnostics
        .as_ref()
        .and_then(|d| d.phase("board_entry_finishing"));
    for (fact, entry) in reached.iter().zip(entries) {
        match entry {
            Some(BoardEntry::Run(mut card)) => {
                if !fact.archived {
                    on_board.push((fact.id.clone(), card.touched_seq));
                }
                withhold_run(&mut card);
                crate::work_board::settings_requests_now(work, settings, &mut card.questions)
                    .await?;
                crate::work_board::name_tagged_run(&mut card, &names);
                cards.push(card);
            }
            Some(BoardEntry::Free(mut card)) => {
                on_board.push((fact.id.clone(), card.touched_seq));
                withhold_free(&mut card);
                crate::work_board::settings_requests_now(work, settings, &mut card.questions)
                    .await?;
                crate::work_board::name_tagged_free(&mut card, &names);
                free_cards.push(card);
            }
            Some(BoardEntry::Archived(card)) => {
                archived_count += 1;
                if !whole && touched_of(&fact.id)? > since {
                    archived.push(card.id);
                }
            }
            None => {}
        }
    }
    drop(finishing_phase);
    let _response_phase = diagnostics
        .as_ref()
        .and_then(|d| d.phase("board_response_finishing"));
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
        let order: Vec<String> = board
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
    let mut runs: Vec<KanbanRun> = board.runs.into_values().map(|(_, run)| run).collect();
    runs.sort_by(|a, b| a.run_id.cmp(&b.run_id));
    let runs_now = runs_fingerprint(&runs);
    let recipients = default_recipients(settings).await?;
    let recipients_now = fingerprint(names_fingerprint(&recipients));
    let looks = board_looks(settings).await?;
    let looks_now = fingerprint(looks_fingerprint(&looks));
    let people = board_people(settings).await?;
    let people_now = fingerprint(people_fingerprint(&people));

    // Only server-validated membership contributes to a card's completeness.
    let board_cards: Vec<NodeId> = on_board.iter().map(|(id, _)| id.clone()).collect();
    let held_ids: Vec<NodeId> = held
        .receipt_items
        .keys()
        .filter_map(|id| serde_json::from_value(serde_json::Value::String(id.clone())).ok())
        .collect();
    let mut by_card: BTreeMap<NodeId, BTreeSet<NodeId>> = board_cards
        .iter()
        .map(|id| (id.clone(), BTreeSet::new()))
        .collect();
    let membership_phase = diagnostics
        .as_ref()
        .and_then(|d| d.phase("board_receipt_membership"));
    if membership_phase.is_some() {
        eprintln!(
            "board receipt membership start: held_items={} cards={}",
            held_ids.len(),
            board_cards.len()
        );
    }
    let membership = work
        .board_receipt_members_at(&board_cards, &held_ids, at)
        .await?;
    if membership_phase.is_some() {
        eprintln!(
            "board receipt membership complete: pairs={}",
            membership.len()
        );
    }
    drop(membership_phase);
    for (item, card) in membership {
        if let Some(items) = by_card.get_mut(&card) {
            items.insert(item);
        }
    }
    let hydrated: BTreeSet<NodeId> = reached.iter().map(|fact| fact.id.clone()).collect();
    let mut receipt_cards = BTreeMap::new();
    let mut items = BTreeSet::new();
    let digest_phase = diagnostics
        .as_ref()
        .and_then(|d| d.phase("board_receipt_card_digests"));
    if digest_phase.is_some() {
        eprintln!("board receipt card digests start: cards={}", by_card.len());
    }
    let identity_digest =
        |members: &BTreeSet<NodeId>| board_digest(members.iter().map(|id| (id.as_str(), 0)));
    let incomplete: Vec<NodeId> = by_card
        .iter()
        .filter(|(card, members)| {
            hydrated.contains(*card)
                || !members.contains(*card)
                || held.receipt_cards.get(card.as_str()) != Some(&identity_digest(members))
        })
        .map(|(card, _)| card.clone())
        .collect();
    let discovery_calls = usize::from(!incomplete.is_empty());
    if !incomplete.is_empty() {
        if digest_phase.is_some() {
            eprintln!("board receipt card discovery start");
        }
        identity_discovery();
        let discovered = work.board_receipt_items_by_card_at(&incomplete, at).await?;
        for (card, found) in discovered {
            if let Some(members) = by_card.get_mut(&card) {
                members.extend(found);
            }
        }
    }
    for (card, members) in &mut by_card {
        // Roots come from the current server selection, never the held token.
        members.insert(card.clone());
        receipt_cards.insert(card.to_string(), identity_digest(members));
        items.extend(members.iter().cloned());
    }
    if digest_phase.is_some() {
        eprintln!(
            "board receipt card digests complete: cards={} discovery_calls={} items={}",
            receipt_cards.len(),
            discovery_calls,
            items.len()
        );
    }
    drop(digest_phase);
    let mut metadata_revision = work.metadata_revision().await?;
    let revision_changed = held.metadata_revision != Some(metadata_revision);
    let selected: Vec<NodeId> = items
        .iter()
        .filter(|id| revision_changed || !held.receipt_items.contains_key(id.as_str()))
        .cloned()
        .collect();
    let mut receipt_items: BTreeMap<String, String> = items
        .iter()
        .filter_map(|id| {
            held.receipt_items
                .get(id.as_str())
                .map(|print| (id.to_string(), print.clone()))
        })
        .collect();
    let receipt_metadata = if revision_changed || !selected.is_empty() {
        // The revision and selected receipts share one storage capture. A later
        // receipt write remains above this token even with a still graph clock.
        let capture_phase = diagnostics
            .as_ref()
            .and_then(|d| d.phase("board_receipt_metadata_capture"));
        if capture_phase.is_some() {
            eprintln!(
                "board receipt metadata capture start: selected={}",
                selected.len()
            );
        }
        let metadata = work.receipt_metadata_at(at, &selected).await?;
        if capture_phase.is_some() {
            eprintln!(
                "board receipt metadata capture complete: rows={}",
                metadata.receipts.len()
            );
        }
        drop(capture_phase);
        let mut current: BTreeMap<String, Vec<crate::dto::KanbanReceipt>> = selected
            .iter()
            .map(|id| (id.to_string(), Vec::new()))
            .collect();
        for row in metadata.receipts {
            current
                .entry(row.item.to_string())
                .or_default()
                .push(crate::dto::KanbanReceipt {
                    to: row.recipient,
                    stage: row.stage.as_str().to_owned(),
                    at: row.at,
                });
        }
        let mut changed = BTreeMap::new();
        for (id, receipts) in current {
            let names: Vec<String> = receipts
                .iter()
                .flat_map(|receipt| {
                    [
                        receipt.to.clone(),
                        receipt.stage.clone(),
                        receipt.at.to_string(),
                    ]
                })
                .collect();
            let print = fingerprint(names_fingerprint(&names));
            if held.receipt_items.get(&id) != Some(&print) {
                changed.insert(id.clone(), receipts);
            }
            receipt_items.insert(id, print);
        }
        // When only new items were selected, do not acknowledge a concurrent
        // revision change for existing items whose receipts were not captured.
        if revision_changed || selected.len() == items.len() {
            metadata_revision = metadata.revision;
        }
        (!changed.is_empty() || whole).then_some(changed)
    } else {
        None
    };
    if _total_phase.is_some() {
        eprintln!(
            "board read complete: cards={} receipt_cards={} receipt_items={}",
            on_board.len(),
            receipt_cards.len(),
            receipt_items.len()
        );
    }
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
        receipt_metadata,
        held: KanbanBoardHeld {
            metadata_revision: Some(metadata_revision),
            receipt_items,
            receipt_cards,
            columns: Some(columns_now),
            orders: orders_now,
            runs: Some(runs_now),
            recipients: Some(recipients_now),
            looks: Some(looks_now),
            people: Some(people_now),
        },
    })
}

impl From<hylla_storage::WorkBoardHeader> for crate::dto::KanbanBoardHeader {
    fn from(header: hylla_storage::WorkBoardHeader) -> Self {
        Self {
            id: header.card_id.to_string(),
            title: header.title,
            step_key: header.step_key,
            run_id: header.run_id.map(|id| id.to_string()),
            column: header.column_name,
            parent: header.parent_id.map(|id| id.to_string()),
            author: header.author,
            version: header.card_version,
            pinned: header.pinned,
            manual_order_key: header.manual_order_key,
            manual_order_seq: header.manual_order_seq.map(write_number),
            activity_seq: write_number(header.activity_seq),
            created_seq: write_number(header.created_seq),
            topped_seq: write_number(header.topped_seq),
            updated_seq: write_number(header.updated_seq),
            touched_seq: write_number(header.touched_seq),
            kind: header.kind,
            colour: header.colour,
            archived: header.archived,
            comment_count: header.comment_count,
            open_question_count: header.open_question_count,
            last_other_comment_seq: header.last_other_comment_seq.map(write_number),
            last_open_question_seq: header.last_open_question_seq.map(write_number),
            attachment_count: header.attachment_count,
            unreceived_count: header.unreceived_count,
            last_change: header.last_change,
        }
    }
}

/// Current headers, or only the indexed changes after a held metadata revision.
/// Settings are read on every call because their changes need no graph write.
///
/// # Errors
/// A negative revision, malformed pending decision, or store/settings read failure.
pub async fn kanban_board_headers(
    work: &WorkGraph,
    settings: &SettingsDb,
    person: Option<&Author>,
    request: &crate::dto::KanbanBoardHeadersRequest,
) -> Result<crate::dto::KanbanBoardHeaders, KanbanBoardError> {
    use crate::dto::{KanbanBoardHeaderCursor, KanbanBoardHeaderOverlay, KanbanBoardHeaders};
    use hylla_work::settings_request::DecisionsAhead;

    if let Some(cursor) = &request.cursor
        && cursor.revision < 0
    {
        return Err(KanbanBoardError::BadSince {
            since: cursor.revision,
        });
    }
    if let Some(runs_revision) = request
        .cursor
        .as_ref()
        .and_then(|cursor| cursor.runs_revision)
        && runs_revision < 0
    {
        return Err(KanbanBoardError::BadSince {
            since: runs_revision,
        });
    }
    let revision = work.metadata_revision().await?;
    let mut reset = request
        .cursor
        .as_ref()
        .is_none_or(|cursor| cursor.revision > revision);
    let after = if reset {
        None
    } else {
        request.cursor.as_ref().map(|c| c.revision)
    };
    let held_runs_revision = if reset {
        None
    } else {
        request
            .cursor
            .as_ref()
            .and_then(|cursor| cursor.runs_revision)
    };
    let mut feed = work
        .board_header_feed_with_runs(after, held_runs_revision)
        .await?;
    // Identity and the run revision belong to the same captured transaction.
    let mut store_id = feed.store_id.clone();
    if !reset
        && request
            .cursor
            .as_ref()
            .is_some_and(|c| c.store_id != store_id)
    {
        reset = true;
        feed = work.board_header_feed_with_runs(None, None).await?;
        store_id = feed.store_id.clone();
    }

    // Only pending settings requests are inspected, never the board's card facts.
    let pin = work
        .recipient_items_head_at(Vec::new(), feed.graph_pin)
        .await?;
    let ahead = DecisionsAhead::read(work, &pin, settings).await?;
    let mut settings_overlay = Vec::new();
    for id in ahead.cards() {
        let answered_question_count = i64::try_from(
            ahead
                .by_question
                .values()
                .filter(|decision| decision.card == id)
                .count(),
        )
        .map_err(|e| KanbanBoardError::Corrupt {
            id: id.to_string(),
            reason: e.to_string(),
        })?;
        settings_overlay.push(KanbanBoardHeaderOverlay {
            id: id.to_string(),
            column: ahead.column.clone(),
            answered_question_count,
        });
    }
    let looks = board_looks(settings).await?;
    let people = board_people(settings).await?;
    Ok(KanbanBoardHeaders {
        reset,
        cursor: KanbanBoardHeaderCursor {
            store_id,
            revision: feed.revision,
            runs_revision: Some(feed.runs_revision),
        },
        runs: feed.runs.map(crate::work_board::header_runs).transpose()?,
        at: write_number(feed.graph_pin),
        headers: feed.headers.into_iter().map(Into::into).collect(),
        removed: if reset {
            Vec::new()
        } else {
            feed.tombstones
                .into_iter()
                .map(|header| header.card_id.to_string())
                .collect()
        },
        settings_overlay,
        columns: declared_columns(settings).await?,
        recipients_default: default_recipients(settings).await?,
        looks: KanbanBoardLooks {
            archived_lane_shown: looks.archived_lane_shown,
            sub_cards_separate: looks.sub_cards_separate,
            card_kinds: looks.card_kinds,
            entry_labels: looks.entry_labels,
            colours: looks.colours,
        },
        people: KanbanBoardPeople {
            participants: people.participants,
            sessions: people.sessions,
            aliases: people.aliases,
        },
        person: person.map(|p| p.as_str().to_owned()),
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
/// has decided reads decided, as on the board, and an open one says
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
    // Every card's facts order the lane; only the page's cards' threads are read.
    let board = BoardFacts::read_now(work, settings).await?;
    let at = write_number(board.at);
    let lane = &board.order.archived;
    let facts: BTreeMap<&NodeId, &hylla_storage::WorkCardFacts> =
        board.facts.iter().map(|fact| (&fact.id, fact)).collect();
    let fact_of = |id: &NodeId| {
        facts
            .get(id)
            .copied()
            .ok_or_else(|| KanbanBoardError::Corrupt {
                id: id.as_str().to_owned(),
                reason: "archived card has no compact facts at the pin".to_owned(),
            })
    };
    let key_of = |id: &NodeId| -> Result<(i64, String), KanbanBoardError> {
        Ok((fact_of(id)?.current_start.value(), id.as_str().to_owned()))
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
        let entry = board.entries(work, &[fact_of(id)?]).await?.pop().flatten();
        let Some(BoardEntry::Archived(mut card)) = entry else {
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
