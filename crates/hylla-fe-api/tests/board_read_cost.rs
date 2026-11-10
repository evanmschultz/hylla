//! Selected-card hydration on the shared desktop and phone fe-api path.
//!
//! Direct fe-api calls measure backend poll latency, not IPC or phone transport.
//! The real adapter counts payload rows, mapped edge rows and compact card facts.
//! These row bounds do not measure settings reads or all SQLite VM work.

#![cfg(feature = "work-board")]

#[path = "../../hylla-work/tests/support/big_board.rs"]
mod big_board;

use hylla_fe_api::board_sync::{kanban_board_headers, kanban_board_since};
use hylla_fe_api::work_board::{kanban_card, kanban_card_detail, kanban_card_now};
use hylla_fe_api::{
    KanbanBoardChanges, KanbanBoardHeadersRequest, KanbanBoardSinceRequest,
    KanbanCardDetailRequest, KanbanCardDetailResponse,
};
use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};
use std::time::Instant;

#[tokio::test]
async fn indexed_header_feed_returns_only_one_changed_card_on_the_large_board() {
    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let before = rows(work);
    let started = Instant::now();
    let scope =
        hylla_model::Scope::Artifact(hylla_model::ArtifactRef::new("hylla.work", "main").unwrap());
    let first = work
        .storage()
        .work_board_header_feed(&scope, None)
        .await
        .expect("headers");
    assert_eq!(first.headers.len(), big_board::CARDS);
    assert!(first.tombstones.is_empty());
    let empty = work
        .storage()
        .work_board_header_feed(&scope, Some(first.revision))
        .await
        .expect("empty delta");
    assert!(empty.headers.is_empty() && empty.tombstones.is_empty());
    assert_eq!(
        rows(work),
        before,
        "header reads never hydrate graph payloads"
    );
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "header-delta-comment".into(),
            author: Author::new("writer").unwrap(),
            body: "one change".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, fixture.seeded.newer.clone())],
    )
    .await
    .expect("comment");
    let before = rows(work);
    let delta = work
        .storage()
        .work_board_header_feed(&scope, Some(first.revision))
        .await
        .expect("one delta");
    assert_eq!(delta.headers.len(), 1);
    assert_eq!(delta.headers[0].card_id, fixture.seeded.newer);
    assert!(delta.tombstones.is_empty());
    assert_eq!(rows(work), before, "delta never hydrates graph payloads");
    eprintln!(
        "large header feed initial={} unchanged=0 changed={} elapsed={:?}",
        first.headers.len(),
        delta.headers.len(),
        started.elapsed()
    );
}

fn rows(work: &WorkGraph) -> u64 {
    work.reader_payload_row_count()
        .expect("real SQLite payload observer")
}

fn edges(work: &WorkGraph) -> u64 {
    work.reader_edge_row_count()
        .expect("real SQLite edge observer")
}

/// Every column the fixture spreads its cards over, declared as the app holds them.
async fn board_settings() -> SettingsDb {
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    for column in big_board::SPREAD_COLUMNS
        .into_iter()
        .chain([big_board::MOVE_COLUMN])
    {
        settings
            .vocab_column_declare(column, 1000)
            .await
            .expect("column");
    }
    settings
}

/// A whole answer, then one comment on `target`: the whole answer, and the request
/// of the poll that follows it.
async fn one_comment_after_a_whole_answer(
    work: &WorkGraph,
    settings: &SettingsDb,
    target: &NodeId,
) -> (KanbanBoardChanges, KanbanBoardSinceRequest) {
    // Keep baseline counters separate from the measured poll.
    let diagnostics = work
        .read_diagnostics()
        .expect("real SQLite read diagnostics");
    diagnostics.enable(true);
    use hylla_storage_sqlite::read_diagnostics::ReadEvent;
    let captured_before = diagnostics.total(ReadEvent::MetadataReceipt);
    let conversions_before = diagnostics.total(ReadEvent::ReceiptConversion);
    let lookups_before = diagnostics.total(ReadEvent::ReceiptsOfCall);
    let baseline_started = Instant::now();
    let first = kanban_board_since(work, settings, None, &KanbanBoardSinceRequest::default())
        .await
        .expect("whole answer");
    diagnostics.enable(false);
    let captured = diagnostics.total(ReadEvent::MetadataReceipt) - captured_before;
    let conversions = diagnostics.total(ReadEvent::ReceiptConversion) - conversions_before;
    let lookups = diagnostics.total(ReadEvent::ReceiptsOfCall) - lookups_before;
    assert!(
        captured >= big_board::RECEIPTS as u64,
        "large receipt control"
    );
    assert!(
        lookups >= big_board::COMMENTS as u64,
        "whole-board lookup control"
    );
    // Allow repeated projections of matching rows, but not a full capture per item.
    let conversion_budget = 8 * captured + lookups;
    assert!(
        conversions <= conversion_budget,
        "whole answer converted {conversions} receipts for {lookups} item lookups and {captured} captured rows; budget={conversion_budget}"
    );
    eprintln!(
        "poll preparation: baseline={:?}",
        baseline_started.elapsed()
    );
    assert_eq!(first.since, 0);
    let write_started = Instant::now();
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "poll-cost-comment".into(),
            author: Author::new("orch").expect("author"),
            body: "one more comment".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, target.clone())],
    )
    .await
    .expect("comment");
    eprintln!(
        "poll preparation: comment_write={:?}",
        write_started.elapsed()
    );
    let ask = KanbanBoardSinceRequest {
        since: first.at,
        store_id: Some(first.store_id.clone()),
        held: first.held.clone(),
    };
    (first, ask)
}

/// Every board view on the desktop and the phone keeps up through this read
/// after each write. One comment on a large board must cost about one card
/// open, never the board: no other card's thread and no card's history.
#[tokio::test]
async fn a_poll_after_one_comment_reads_only_the_changed_cards_thread() {
    let total_started = Instant::now();
    let fixture_started = Instant::now();
    let fixture = big_board::settled_board().await;
    eprintln!(
        "poll payload timing: fixture={:?}",
        fixture_started.elapsed()
    );
    let preparation_started = Instant::now();
    let work = &fixture.work;
    let settings = board_settings().await;
    let target = fixture.seeded.newer.clone();
    let (first, ask) = one_comment_after_a_whole_answer(work, &settings, &target).await;
    eprintln!(
        "poll payload timing: preparation={:?}",
        preparation_started.elapsed()
    );
    let before = rows(work);
    let poll_started = Instant::now();
    let changes = kanban_board_since(work, &settings, None, &ask)
        .await
        .expect("changes");
    let poll_elapsed = poll_started.elapsed();
    let poll_rows = rows(work) - before;
    eprintln!("poll payload timing: kanban_board_since={poll_elapsed:?}");
    assert_eq!(changes.since, first.at, "answered from the reader's copy");
    assert_eq!(changes.store_id, first.store_id);
    assert_eq!(
        changes
            .free_cards
            .iter()
            .map(|card| card.id.as_str())
            .collect::<Vec<_>>(),
        [target.as_str()]
    );
    assert!(changes.cards.is_empty() && changes.removed.is_empty());
    assert_eq!(changes.open_count, first.open_count);

    let controls_started = Instant::now();
    let before = rows(work);
    kanban_card(work, target.as_str()).await.expect("card open");
    let open_rows = rows(work) - before;
    let before = rows(work);
    work.head().await.expect("broad-read positive control");
    let broad_rows = rows(work) - before;
    eprintln!(
        "poll payload timing: control_reads={:?}",
        controls_started.elapsed()
    );
    // The store id and the card's first version are the only reads a card
    // open does not make. An oracle for unrelated hydration, never a capacity limit.
    let budget = open_rows + 4;
    eprintln!("poll payload rows: poll={poll_rows} card_open={open_rows} broad={broad_rows}");
    assert!(
        broad_rows > big_board::COMMENTS as u64,
        "observer must detect a broad read"
    );
    assert!(
        poll_rows <= budget,
        "a poll after one comment hydrated {poll_rows} rows; budget={budget}"
    );
    eprintln!("poll payload timing: total={:?}", total_started.elapsed());
}

/// Finding which cards changed must not walk the board's edges: a poll after one
/// comment maps about the edges one card open maps, never every card's files and
/// receipts.
#[tokio::test]
async fn a_poll_after_one_comment_maps_no_board_wide_edges() {
    let total_started = Instant::now();
    let fixture_started = Instant::now();
    let fixture = big_board::settled_board().await;
    eprintln!("poll edge timing: fixture={:?}", fixture_started.elapsed());
    let preparation_started = Instant::now();
    let work = &fixture.work;
    let settings = board_settings().await;
    let target = fixture.seeded.newer.clone();
    let (_first, ask) = one_comment_after_a_whole_answer(work, &settings, &target).await;
    eprintln!(
        "poll edge timing: preparation={:?}",
        preparation_started.elapsed()
    );

    let diagnostics = work
        .read_diagnostics()
        .expect("real SQLite read diagnostics");
    diagnostics.enable(true);
    eprintln!(
        "poll edge start: held_items={} held_cards={}",
        ask.held.receipt_items.len(),
        ask.held.receipt_cards.len()
    );
    let before = edges(work);
    let poll_started = Instant::now();
    let changes = kanban_board_since(work, &settings, None, &ask)
        .await
        .expect("changes");
    let poll_elapsed = poll_started.elapsed();
    diagnostics.enable(false);
    let poll_edges = edges(work) - before;
    eprintln!("poll edge timing: kanban_board_since={poll_elapsed:?}");
    // Row counts cannot see repeated scope-only SQLite index walks. Leave ample
    // scheduling headroom while keeping an incremental poll below a whole-board wait.
    assert!(
        poll_elapsed < std::time::Duration::from_secs(2),
        "one-comment incremental poll exceeded the 2s backend tripwire: {poll_elapsed:?}"
    );
    assert_eq!(
        changes
            .free_cards
            .iter()
            .map(|card| card.id.as_str())
            .collect::<Vec<_>>(),
        [target.as_str()],
        "the poll still finds the changed card"
    );

    let controls_started = Instant::now();
    let before = edges(work);
    kanban_card(work, target.as_str()).await.expect("card open");
    let open_edges = edges(work) - before;
    let before = edges(work);
    work.head().await.expect("broad-read positive control");
    let broad_edges = edges(work) - before;
    eprintln!(
        "poll edge timing: control_reads={:?}",
        controls_started.elapsed()
    );
    // The poll's own pending-request and decision reads, which a card open does not
    // make. An oracle for board-wide walks, never a capacity limit.
    let budget = open_edges + 16;
    eprintln!("poll edge rows: poll={poll_edges} card_open={open_edges} broad={broad_edges}");
    assert!(
        broad_edges >= big_board::COMMENTS as u64,
        "observer must detect a broad edge read"
    );
    assert!(
        poll_edges <= budget,
        "a poll after one comment mapped {poll_edges} edges; budget={budget}"
    );
    eprintln!("poll edge timing: total={:?}", total_started.elapsed());
}

/// A receipt-only refresh must invalidate selected detail while the graph clock
/// stands still, capturing that card's receipts rather than the whole board.
#[tokio::test]
async fn a_poll_after_one_receipt_captures_only_the_changed_items_receipts() {
    use hylla_storage_sqlite::read_diagnostics::ReadEvent;
    use hylla_work::ReceiptStage;

    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = board_settings().await;
    let diagnostics = work
        .read_diagnostics()
        .expect("real SQLite read diagnostics");
    diagnostics.enable(false);
    let first = kanban_board_headers(work, &settings, None, &KanbanBoardHeadersRequest::default())
        .await
        .expect("whole header list");
    assert!(first.reset);
    assert_eq!(first.headers.len(), big_board::CARDS);
    let card_id = fixture.seeded.newer.as_str();
    let KanbanCardDetailResponse::Fresh { token, detail } = kanban_card_detail(
        work,
        &settings,
        &KanbanCardDetailRequest {
            id: card_id.to_owned(),
            if_none_match: None,
        },
    )
    .await
    .expect("initial selected detail") else {
        panic!("initial detail must be fresh");
    };
    let card = detail.free_card.as_ref().expect("known fixture card");
    let item = card.comments.first().expect("existing fixture comment");
    let target: NodeId =
        serde_json::from_value(serde_json::json!(item.id)).expect("fixture comment id");
    let conditional = KanbanCardDetailRequest {
        id: card_id.to_owned(),
        if_none_match: Some(token.clone()),
    };
    assert_eq!(
        kanban_card_detail(work, &settings, &conditional)
            .await
            .expect("unchanged detail control"),
        KanbanCardDetailResponse::Unchanged {
            token: token.clone()
        }
    );
    let selected_items: Vec<NodeId> = std::iter::once(card.id.as_str())
        .chain(card.comments.iter().map(|item| item.id.as_str()))
        .chain(card.questions.iter().flat_map(|question| {
            std::iter::once(question.id.as_str())
                .chain(question.answers.iter().map(|answer| answer.id.as_str()))
        }))
        .chain(card.outcomes.iter().map(|item| item.id.as_str()))
        .map(|id| serde_json::from_value(serde_json::json!(id)).expect("selected item id"))
        .collect();
    let graph = work.high_water().await.expect("graph mark");
    let revision = work.metadata_revision().await.expect("metadata revision");
    assert_eq!(first.cursor.revision, revision);
    let before = work
        .receipts_of(std::slice::from_ref(&target))
        .await
        .expect("item receipts before write");
    let recipient = Author::new("receipt-cost-reader").expect("new recipient");
    assert!(
        before[&target]
            .iter()
            .all(|receipt| receipt.to != recipient.as_str())
    );
    let written = work
        .record_receipt(&target, &recipient, ReceiptStage::Received)
        .await
        .expect("one new receipt");
    assert!(
        written.written,
        "the receipt must be inserted, not deduplicated"
    );
    assert_eq!(
        work.high_water().await.expect("unchanged graph mark"),
        graph
    );
    assert_eq!(
        work.metadata_revision()
            .await
            .expect("changed metadata revision"),
        revision + 1
    );
    // Read the independent oracle before measuring, so its capture cannot inflate
    // the poll's count or hide a board-wide capture behind an unrelated budget.
    let expected = work
        .receipts_of(std::slice::from_ref(&target))
        .await
        .expect("item receipts after write");
    let expected = &expected[&target];
    assert_eq!(expected.len(), before[&target].len() + 1);
    let expected_count = expected.len() as u64;
    assert!(expected_count < big_board::RECEIPTS as u64);
    // Detail captures the selected thread, not only the changed item. Its exact
    // receipt set is the budget; no unrelated board receipt belongs in it.
    let selected_receipts = work
        .receipts_of(&selected_items)
        .await
        .expect("selected-card receipt oracle");
    let selected_count = selected_receipts.values().map(Vec::len).sum::<usize>() as u64;
    assert!(selected_count >= expected_count && selected_count < big_board::RECEIPTS as u64);
    let broad_before = diagnostics.total(ReadEvent::MetadataReceipt);
    diagnostics.enable(true);
    let broad = work.head().await;
    diagnostics.enable(false);
    let broad_captured = diagnostics.total(ReadEvent::MetadataReceipt) - broad_before;
    let broad = broad.expect("broad receipt control");
    assert!(
        broad_captured >= big_board::RECEIPTS as u64,
        "observer must see board-wide capture"
    );
    assert!(
        broad
            .ids_of(WorkNodeKind::Comment)
            .iter()
            .map(|id| broad.receipts_of(id).expect("broad receipts").len())
            .sum::<usize>()
            >= big_board::RECEIPTS,
        "the real fixture must retain its board-wide receipt population"
    );
    let request = KanbanBoardHeadersRequest {
        cursor: Some(first.cursor.clone()),
    };
    let captured_before = diagnostics.total(ReadEvent::MetadataReceipt);
    diagnostics.enable(true);
    let changes = kanban_board_headers(work, &settings, None, &request).await;
    let result = kanban_card_detail(work, &settings, &conditional).await;
    diagnostics.enable(false);
    let captured = diagnostics.total(ReadEvent::MetadataReceipt) - captured_before;
    let changes = changes.expect("receipt-only header refresh");
    let KanbanCardDetailResponse::Fresh {
        token: next_token,
        detail,
    } = result.expect("receipt-only conditional detail")
    else {
        panic!("a receipt-only write must invalidate the selected detail token");
    };
    assert_ne!(next_token, token);
    assert_eq!(
        work.high_water().await.expect("graph mark after poll"),
        graph
    );
    assert_eq!(changes.at, first.at);
    assert_eq!(changes.cursor.store_id, first.cursor.store_id);
    assert_eq!(changes.cursor.revision, revision + 1);
    assert!(!changes.reset && changes.removed.is_empty());
    assert!(changes.headers.iter().all(|header| header.id == card_id));
    let card = detail.free_card.as_ref().expect("selected current card");
    assert_eq!(card.id, card_id);
    let item = card
        .comments
        .iter()
        .find(|item| item.id == target.as_str())
        .expect("changed item in current detail");
    assert!(!item.receipts_unavailable);
    let mut actual: Vec<_> = item
        .receipts
        .iter()
        .map(|receipt| {
            (
                receipt.to.as_str(),
                receipt.stage.as_str(),
                receipt.at.as_str(),
            )
        })
        .collect();
    let mut expected: Vec<_> = expected
        .iter()
        .map(|receipt| {
            (
                receipt.to.as_str(),
                receipt.stage.as_str(),
                receipt.at.as_str(),
            )
        })
        .collect();
    actual.sort_unstable();
    expected.sort_unstable();
    assert_eq!(
        actual, expected,
        "deliver every current receipt of the changed item"
    );
    assert!(
        captured > 0,
        "the observer must see the new receipt capture"
    );
    assert!(
        captured <= selected_count,
        "receipt-only headers and detail captured {captured} receipt rows; selected card has {selected_count}, changed item has {expected_count}, not the board's {}",
        big_board::RECEIPTS
    );
    eprintln!(
        "receipt capture rows: refresh={captured} selected={selected_count} item={expected_count} broad={broad_captured}"
    );
    assert_eq!(
        kanban_card_detail(
            work,
            &settings,
            &KanbanCardDetailRequest {
                id: card_id.to_owned(),
                if_none_match: Some(next_token.clone()),
            },
        )
        .await
        .expect("current detail token control"),
        KanbanCardDetailResponse::Unchanged { token: next_token }
    );
}

#[tokio::test]
async fn a_refresh_after_one_comment_returns_one_header_without_thread_rows() {
    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = board_settings().await;
    let target = fixture.seeded.newer.clone();
    let before = rows(work);
    let first = kanban_board_headers(work, &settings, None, &KanbanBoardHeadersRequest::default())
        .await
        .expect("whole headers");
    let initial_rows = rows(work) - before;
    assert!(first.reset);
    assert_eq!(first.headers.len(), big_board::CARDS);
    let original = first
        .headers
        .iter()
        .find(|header| header.id == target.as_str())
        .expect("known fixture header");
    let request = KanbanBoardHeadersRequest {
        cursor: Some(first.cursor.clone()),
    };
    let before = rows(work);
    let unchanged = kanban_board_headers(work, &settings, None, &request)
        .await
        .expect("unchanged header control");
    let identity_rows = rows(work) - before;
    assert!(unchanged.headers.is_empty() && unchanged.removed.is_empty());
    assert!(!unchanged.reset);
    assert_eq!(unchanged.cursor, first.cursor);
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "header-refresh-comment".into(),
            author: Author::new("orch").expect("author"),
            body: "one more comment".into(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, target.clone())],
    )
    .await
    .expect("comment");
    let before = rows(work);
    let changes = kanban_board_headers(work, &settings, None, &request)
        .await
        .expect("changed header");
    let payload_rows = rows(work) - before;
    assert!(!changes.reset && changes.removed.is_empty());
    assert_eq!(changes.cursor.store_id, first.cursor.store_id);
    assert!(changes.cursor.revision > first.cursor.revision);
    assert_eq!(changes.headers.len(), 1);
    let header = &changes.headers[0];
    assert_eq!(header.id, target.as_str());
    assert_eq!(header.title.as_deref(), Some("move-newer"));
    assert_eq!(header.comment_count, original.comment_count + 1);
    let wire = serde_json::to_value(header).expect("header wire contract");
    let mut fields: Vec<_> = wire
        .as_object()
        .expect("header object")
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    let mut expected_fields = vec![
        "id",
        "title",
        "step_key",
        "run_id",
        "column",
        "parent",
        "author",
        "version",
        "pinned",
        "manual_order_key",
        "manual_order_seq",
        "activity_seq",
        "created_seq",
        "topped_seq",
        "updated_seq",
        "touched_seq",
        "kind",
        "colour",
        "archived",
        "comment_count",
        "open_question_count",
        "last_other_comment_seq",
        "last_open_question_seq",
        "attachment_count",
        "unreceived_count",
        "last_change",
    ];
    expected_fields.sort_unstable();
    assert_eq!(
        fields, expected_fields,
        "headers carry no body or thread/item identities"
    );
    // The durable metadata identity needs no card or thread payload.
    assert_eq!(initial_rows, 0, "initial headers must not hydrate payloads");
    assert_eq!(
        identity_rows, 0,
        "unchanged headers must not hydrate payloads"
    );
    assert_eq!(
        payload_rows, identity_rows,
        "changed header hydrated extra graph payloads"
    );
    let before = rows(work);
    let detail = kanban_card_now(work, &settings, target.as_str())
        .await
        .expect("detail control");
    let detail_rows = rows(work) - before;
    assert!(
        !detail
            .free_card
            .as_ref()
            .expect("free card")
            .comments
            .is_empty()
    );
    assert!(
        detail_rows > identity_rows,
        "observer must detect thread hydration"
    );
    eprintln!(
        "header payload rows: initial={initial_rows} unchanged={identity_rows} changed={payload_rows} detail={detail_rows}"
    );
}

#[tokio::test]
async fn an_unchanged_poll_does_not_reload_compact_card_facts() {
    use hylla_storage_sqlite::read_diagnostics::ReadEvent;

    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = board_settings().await;
    let diagnostics = work.read_diagnostics().expect("real SQLite diagnostics");
    diagnostics.enable(true);
    let before = diagnostics.total(ReadEvent::CardFactsRow);
    let baseline = kanban_board_since(work, &settings, None, &KanbanBoardSinceRequest::default())
        .await
        .expect("legacy whole-read positive control");
    let baseline_rows = diagnostics.total(ReadEvent::CardFactsRow) - before;
    assert_eq!(baseline.open_count, big_board::CARDS);
    assert!(
        baseline_rows >= big_board::CARDS as u64,
        "whole-read control"
    );
    let before = diagnostics.total(ReadEvent::CardFactsRow);
    let payload_before = rows(work);
    let first = kanban_board_headers(work, &settings, None, &KanbanBoardHeadersRequest::default())
        .await
        .expect("whole header baseline");
    let initial_rows = diagnostics.total(ReadEvent::CardFactsRow) - before;
    let initial_payload_rows = rows(work) - payload_before;
    assert!(first.reset);
    assert_eq!(first.headers.len(), big_board::CARDS);
    let before = diagnostics.total(ReadEvent::CardFactsRow);
    let payload_before = rows(work);
    let changes = kanban_board_headers(
        work,
        &settings,
        None,
        &KanbanBoardHeadersRequest {
            cursor: Some(first.cursor.clone()),
        },
    )
    .await
    .expect("unchanged header poll");
    let poll_rows = diagnostics.total(ReadEvent::CardFactsRow) - before;
    let poll_payload_rows = rows(work) - payload_before;
    diagnostics.enable(false);
    assert_eq!(changes.at, first.at);
    assert_eq!(changes.cursor, first.cursor);
    assert!(!changes.reset);
    assert!(changes.headers.is_empty() && changes.removed.is_empty());
    assert_eq!(initial_rows, 0, "initial headers must use their own index");
    assert_eq!(
        poll_rows, 0,
        "unchanged poll reloaded {poll_rows} compact facts"
    );
    assert_eq!(
        initial_payload_rows, 0,
        "initial headers must not hydrate payloads"
    );
    assert_eq!(
        poll_payload_rows, 0,
        "unchanged poll must not hydrate payloads"
    );
    eprintln!(
        "header facts: whole={baseline_rows} initial={initial_rows} unchanged={poll_rows}; payloads: initial={initial_payload_rows} unchanged={poll_payload_rows}"
    );
}

#[tokio::test]
async fn selected_card_detail_does_not_compute_column_position() {
    use hylla_storage_sqlite::read_diagnostics::ReadEvent;

    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = board_settings().await;
    let target = fixture.seeded.card.to_string();
    let baseline = kanban_card_now(work, &settings, &target)
        .await
        .expect("selected card baseline");
    let diagnostics = work.read_diagnostics().expect("real SQLite diagnostics");
    diagnostics.enable(true);
    let before = diagnostics.total(ReadEvent::CardFactsRow);
    let projected = kanban_card_now(work, &settings, &target)
        .await
        .expect("selected card");
    let detail_rows = diagnostics.total(ReadEvent::CardFactsRow) - before;
    diagnostics.enable(false);
    assert_eq!(
        projected, baseline,
        "retain the whole selected-card projection"
    );
    let opened = projected.free_card.as_ref().expect("free card");
    assert_eq!(opened.id, target);
    assert_eq!(
        opened.position, None,
        "place belongs to the board header, not detail"
    );
    assert_eq!(
        detail_rows, 1,
        "selected card mapped {detail_rows} facts instead of its own one"
    );
}

#[tokio::test]
async fn desktop_and_phone_card_open_reads_only_the_selected_thread() {
    let fixture = big_board::settled_board().await;
    let work = &fixture.work;
    let settings = board_settings().await;
    let target = fixture.seeded.newer.to_string();
    let before = rows(work);
    let projected = kanban_card_now(work, &settings, &target)
        .await
        .expect("projected card");
    let projected_rows = rows(work) - before;
    let before = rows(work);
    let stored = kanban_card(work, &target).await.expect("stored card");
    let stored_rows = rows(work) - before;

    let opened = projected.free_card.as_ref().expect("free card");
    assert!(projected.card.is_none());
    assert_eq!(opened.id, target);
    assert_eq!(opened.title, "move-newer");
    assert_eq!(opened.body, "body");
    assert_eq!(opened.column, big_board::MOVE_COLUMN);
    assert!(opened.thread_held);
    // Odd indices walk the cards; move-newer is card index two.
    let expected_comments = (5..big_board::COMMENTS)
        .step_by(2 * big_board::CARDS)
        .count();
    assert_eq!(opened.comments.len(), expected_comments);
    assert!(
        opened
            .comments
            .iter()
            .all(|c| c.body == "a comment of ordinary length")
    );
    assert_eq!(opened.questions.len(), 1);
    assert_eq!(opened.questions[0].answers.len(), 1);
    assert_eq!(opened.questions[0].body, "a question of ordinary length");
    assert_eq!(
        opened.questions[0].answers[0].body,
        "an answer of ordinary length"
    );
    assert_eq!(
        stored, projected,
        "without decisions both public paths agree"
    );

    // This fixture allows two reads per target item plus its possible two receipt
    // rows. It is an oracle for unrelated hydration, never a product capacity limit.
    let target_items = 1 + expected_comments + 2;
    let budget = (2 * target_items + 4 * expected_comments) as u64;
    let before = rows(work);
    let head = work.head().await.expect("broad-read positive control");
    let broad_rows = rows(work) - before;
    assert_eq!(head.ids_of(WorkNodeKind::Card).len(), big_board::CARDS);
    assert!(
        broad_rows > big_board::COMMENTS as u64,
        "observer must detect a broad read"
    );
    eprintln!(
        "card open payload rows: projected={projected_rows} stored={stored_rows} budget={budget} broad={broad_rows}"
    );
    assert!(
        projected_rows <= budget && stored_rows <= budget,
        "selected card hydrated projected={projected_rows}, stored={stored_rows}; budget={budget}"
    );
}
