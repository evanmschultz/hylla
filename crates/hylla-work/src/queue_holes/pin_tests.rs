use super::*;
use crate::WorkEdgeKind;

/// A version written after the pin is no part of a read at that pin.
#[tokio::test]
async fn a_cards_history_stops_at_its_pin() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = hylla_config::Cascade::new();
    for definition in [
        hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
        hylla_config::WORK_LIMITS_DEFAULTS_TOML,
    ] {
        cascade.push(hylla_config::Layer::defaults(definition).expect("definition"));
    }
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
    let work = WorkGraph::open_at(&path, &cascade).await.expect("open");
    let author = Author::new("orch").expect("author");
    let card = work
        .create_card(
            crate::NewCard {
                key: "pinned".to_owned(),
                author: author.clone(),
                title: "Pinned".to_owned(),
                column: "ready".to_owned(),
                body: "body".to_owned(),
                to: Vec::new(),
            },
            &crate::DeclaredColumns::new(["ready"]).expect("columns"),
        )
        .await
        .expect("card");
    let pin = work.high_water().await.expect("mark");
    work.revise(&card, author, "later").await.expect("revised");
    let later = work.high_water().await.expect("mark");

    let at_pin = work.card_history(pin).await.expect("read");
    assert_eq!(at_pin.len(), 1, "{at_pin:?}");
    assert!(at_pin[0].version.snapshot_start <= pin, "{at_pin:?}");
    assert_eq!(
        work.card_history(later).await.expect("read").len(),
        2,
        "the control: both versions are there to leave out"
    );
}

/// Where the whole history says `id` last stood, to hold the narrow read to it.
async fn place_by_whole_history(
    work: &WorkGraph,
    id: &NodeId,
    at: Snapshot,
) -> Result<Option<LastCardPlacement>, WorkError> {
    let history = work.card_history(at).await?;
    let (_, latest) = first_and_latest(&history);
    latest
        .get(id)
        .map(|stored| placement_from(stored, at))
        .transpose()
        .map(Option::flatten)
}

/// Who the whole history says is out of sight, to hold the narrow read to it.
async fn hidden_by_whole_history(
    work: &WorkGraph,
    head: &WorkHead,
    cards: &[NodeId],
    rules: QueueRules<'_>,
) -> Result<BTreeSet<NodeId>, WorkError> {
    let history = work.card_history(head.at()).await?;
    let (_, latest) = first_and_latest(&history);
    let mut hidden = BTreeSet::new();
    for card in cards.iter().filter(|card| !head.ids_contains(card)) {
        let column = latest
            .get(card)
            .map(|stored| crate::decode(stored))
            .transpose()?
            .and_then(|node| node.column);
        if !rules.sight.sees_place(Place::GoneCard {
            column: column.as_deref(),
        }) {
            hidden.insert(card.clone());
        }
    }
    Ok(hidden)
}

/// The narrow read gives the whole history's exact answer, errors included: a card on
/// the board, one revised and deleted, the same card at a pin before its delete, one
/// moved and deleted, one archived on the board, one archived and deleted, one deleted
/// and standing again under its key at pins either side of that, one never written, a
/// closed row that is no card, and a card whose last row cannot be read. The controls:
/// each answer the cases rely on is what it should be.
#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn a_named_cards_place_answers_as_the_whole_history_does() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = hylla_config::Cascade::new();
    for definition in [
        hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
        hylla_config::WORK_LIMITS_DEFAULTS_TOML,
    ] {
        cascade.push(hylla_config::Layer::defaults(definition).expect("definition"));
    }
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
    let work = WorkGraph::open_at(&path, &cascade).await.expect("open");
    let author = Author::new("orch").expect("author");
    let columns = crate::DeclaredColumns::new(["ready", "secret"]).expect("columns");
    let card_in = |key: &str, column: &str| crate::NewCard {
        key: key.to_owned(),
        author: author.clone(),
        title: key.to_owned(),
        column: column.to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    };
    let live = work
        .create_card(card_in("live", "ready"), &columns)
        .await
        .expect("card");
    let revised = work
        .create_card(card_in("revised", "secret"), &columns)
        .await
        .expect("card");
    let revised_now = work
        .revise(&revised, author.clone(), "later")
        .await
        .expect("revised");
    let in_sight = work
        .create_card(card_in("in-sight", "ready"), &columns)
        .await
        .expect("card");
    let bad = work
        .create_card(card_in("bad", "ready"), &columns)
        .await
        .expect("card");
    let comment = work
        .create(
            crate::NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "said".to_owned(),
                author: author.clone(),
                body: "said".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, in_sight.id.clone())],
        )
        .await
        .expect("comment");
    // Its first column is private and its last is not, so a read taking the wrong
    // version gets a different place and a different sight.
    let moved = work
        .create_card(card_in("moved", "secret"), &columns)
        .await
        .expect("card");
    let moved_now = work
        .move_card(&moved, author.clone(), "ready", &columns)
        .await
        .expect("moved");
    let archived = work
        .create_card(card_in("archived", "ready"), &columns)
        .await
        .expect("card");
    work.archive_card(&archived, author.clone())
        .await
        .expect("archived");
    let archived_gone = work
        .create_card(card_in("archived-gone", "secret"), &columns)
        .await
        .expect("card");
    let archived_gone_now = work
        .archive_card(&archived_gone, author.clone())
        .await
        .expect("archived");
    let again = work
        .create_card(card_in("again", "secret"), &columns)
        .await
        .expect("card");
    let before_delete = work.high_water().await.expect("mark");
    work.delete_card(&revised_now).await.expect("deleted");
    work.delete_card(&in_sight).await.expect("deleted");
    work.delete_card(&bad).await.expect("deleted");
    work.delete_card(&moved_now).await.expect("deleted");
    work.delete_card(&archived_gone_now).await.expect("deleted");
    work.delete_card(&again).await.expect("deleted");

    // The create route refuses a deleted key, so a second life comes only from rows
    // already stored, written straight through the adapter.
    assert!(
        matches!(
            work.create_card(card_in("again", "ready"), &columns).await,
            Err(WorkError::AlreadyExists { .. })
        ),
        "control: the route cannot make this row"
    );
    let before_again = work.high_water().await.expect("mark");
    let mut standing_again = work
        .storage()
        .node_versions_by_ids_at(&work.scope, std::slice::from_ref(&again.id), before_again)
        .try_collect::<Vec<_>>()
        .await
        .expect("read")
        .pop()
        .expect("its closed version");
    let mut payload: serde_json::Value =
        serde_json::from_str(standing_again.core.content.as_deref().expect("stored"))
            .expect("json");
    payload["uuid"] = serde_json::json!(uuid::Uuid::new_v4().to_string());
    payload["column"] = serde_json::json!("ready");
    standing_again.core.content = Some(payload.to_string());
    standing_again.version = hylla_model::SnapshotWindow::open(
        Snapshot::committed(before_again.value() / Snapshot::SCALE + 1).expect("pin"),
    );
    work.storage()
        .apply(hylla_model::ChangeSet {
            scope: work.scope.clone(),
            nodes: vec![standing_again],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("it stands again");
    let at = work.high_water().await.expect("mark");
    assert!(at > before_again, "control: the pins differ");
    let never = work.id_for(WorkNodeKind::Card, "never").expect("an id");

    let answers = async |id: &NodeId, at: Snapshot| {
        let whole = place_by_whole_history(&work, id, at).await;
        let narrow = work
            .latest_card_versions(std::slice::from_ref(id), at)
            .await
            .and_then(|latest| {
                latest
                    .get(id)
                    .map(|stored| placement_from(stored, at))
                    .transpose()
                    .map(Option::flatten)
            });
        assert_eq!(
            format!("{narrow:?}"),
            format!("{whole:?}"),
            "{id:?} at {at:?}"
        );
        narrow
    };
    assert!(answers(&live.id, at).await.expect("reads").is_none());
    let place = answers(&revised.id, at)
        .await
        .expect("reads")
        .expect("gone");
    assert_eq!(place.column.as_deref(), Some("secret"));
    assert_eq!(place.version, revised_now.uuid, "its last version");
    assert!(
        answers(&revised.id, before_delete)
            .await
            .expect("reads")
            .is_none(),
        "still on the board at that pin"
    );
    let place = answers(&moved.id, at).await.expect("reads").expect("gone");
    assert_eq!(
        place.column.as_deref(),
        Some("ready"),
        "where it last stood"
    );
    assert_eq!(place.version, moved_now.uuid, "its last version");
    assert!(
        answers(&archived.id, at).await.expect("reads").is_none(),
        "archived is still on the board"
    );
    let place = answers(&archived_gone.id, at)
        .await
        .expect("reads")
        .expect("gone");
    assert_eq!(place.column.as_deref(), Some("secret"));
    assert_eq!(place.version, archived_gone_now.uuid, "its last version");
    let place = answers(&again.id, before_again)
        .await
        .expect("reads")
        .expect("gone at that pin");
    assert_eq!(place.column.as_deref(), Some("secret"));
    assert_eq!(place.version, again.uuid, "the version that closed");
    assert!(
        answers(&again.id, at).await.expect("reads").is_none(),
        "it stands at the latest pin"
    );
    assert!(answers(&never, at).await.expect("reads").is_none());
    assert!(
        answers(&comment.id, at).await.expect("reads").is_none(),
        "a closed comment has no place"
    );
    assert_eq!(
        work.storage()
            .node_versions_by_ids_at(&work.scope, std::slice::from_ref(&comment.id), at)
            .try_collect::<Vec<_>>()
            .await
            .expect("read")
            .len(),
        1,
        "control: the comment's row is there to leave out"
    );
    assert_eq!(
        answers(&bad.id, at)
            .await
            .expect("reads")
            .map(|p| p.card_key),
        Some("bad".to_owned()),
        "control: it reads before it is broken"
    );

    let queue = hylla_settings::shipped_board_queue().expect("the seed");
    let sight = Sight::new(crate::Reader::Agent, BTreeSet::from(["secret".to_owned()]));
    let names = hylla_settings::BoardNames::new(
        hylla_settings::BoardAliases {
            aliases: BTreeMap::new(),
        },
        Vec::new(),
    );
    let columns = crate::BoardColumns::new(
        ["ready", "running", "done", "secret"],
        &BTreeSet::from(["secret".to_owned()]),
    );
    let settled = hylla_settings::shipped_board_settled().expect("the seed");
    let rules = QueueRules {
        queue: &queue,
        sight: &sight,
        names: &names,
        columns: &columns,
        settled: &settled,
    };
    let head = work.head().await.expect("head");
    let cards = [
        live.id.clone(),
        revised.id.clone(),
        in_sight.id.clone(),
        never.clone(),
        comment.id.clone(),
        moved.id.clone(),
        archived.id.clone(),
        archived_gone.id.clone(),
        again.id.clone(),
    ];
    let narrow = work
        .cards_gone_out_of_sight(&head, &cards, rules)
        .await
        .expect("reads");
    assert_eq!(
        narrow,
        hidden_by_whole_history(&work, &head, &cards, rules)
            .await
            .expect("reads")
    );
    assert_eq!(
        narrow,
        BTreeSet::from([
            revised.id.clone(),
            never.clone(),
            comment.id.clone(),
            archived_gone.id.clone(),
        ]),
        "control: out of sight, or naming no place; not one still on the board or in sight"
    );

    let named_again = std::slice::from_ref(&again.id);
    let at_its_gap = work
        .queue_view_of(Vec::new(), named_again, before_again)
        .await
        .expect("a view at that pin");
    let narrow = work
        .cards_gone_out_of_sight(&at_its_gap, named_again, rules)
        .await
        .expect("reads");
    assert_eq!(
        narrow,
        hidden_by_whole_history(&work, &at_its_gap, named_again, rules)
            .await
            .expect("reads")
    );
    assert_eq!(
        narrow,
        BTreeSet::from([again.id.clone()]),
        "control: gone from a private column at that pin, though it stands now"
    );

    let plain = rusqlite::Connection::open(dir.path().join("work.db")).expect("connection");
    let changed = plain
        .execute(
            "UPDATE nodes SET content = 'not a card' WHERE node_id = ?1",
            [bad.id.as_str()],
        )
        .expect("break the row");
    assert!(changed >= 1, "a version to break");
    assert!(answers(&bad.id, at).await.is_err(), "a bad row is loud");
    let named = [bad.id.clone(), revised.id.clone()];
    let narrow = work.cards_gone_out_of_sight(&head, &named, rules).await;
    let whole = hidden_by_whole_history(&work, &head, &named, rules).await;
    assert!(narrow.is_err(), "{narrow:?}");
    assert_eq!(format!("{narrow:?}"), format!("{whole:?}"));
    assert!(
        answers(&revised.id, at).await.is_ok(),
        "another card's bad row stops neither read"
    );
}
