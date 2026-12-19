//! A board-change line records a move, pin, style, archive or restore, edit,
//! re-parent or recipients change on its card. It is the card's history, not
//! its thread: no agent's card read, board read or search carries it, and
//! `hylla_card_history` returns it, as `hylla_board_entry_get` reads it. Every
//! line here is written by the real writers on the real `work.db`, and a
//! negative assertion follows a check that the line it denies is stored.

use super::*;
use crate::tools::search::parse_node_id;

const NOTE: &str = "pelican note";
const PARENT: &str = "parent";

/// Every change an orchestrator can make to `KEY`, each through its tool, after
/// one real comment. Returns that comment's id.
async fn walk_every_change(server: &HyllaServer) -> String {
    let comment = server
        .run_card_comment(CardCommentParams {
            card_key: Some(KEY.into()),
            author: Some("orch".into()),
            body: NOTE.into(),
            notify: Some(false),
            ..CardCommentParams::default()
        })
        .await
        .expect("a real comment");
    server
        .run_card_move(move_to("blocked"))
        .await
        .expect("moved");
    server
        .run_card_pin(CardPinParams {
            card_key: KEY.into(),
            author: "orch".into(),
            pinned: true,
        })
        .await
        .expect("pinned");
    server
        .run_card_style(CardStyleParams {
            card_key: KEY.into(),
            author: "orch".into(),
            kind: None,
            colour: Some("teal".into()),
        })
        .await
        .expect("coloured");
    for (tool, archived) in [
        ("hylla_card_archive", true),
        ("hylla_card_unarchive", false),
    ] {
        server
            .run_card_archive(
                tool,
                archived,
                CardArchiveParams {
                    card_key: KEY.into(),
                    author: "orch".into(),
                    archive_reach: None,
                },
            )
            .await
            .expect("archived, then restored");
    }
    server
        .run_card_create(CardCreateParams {
            card_id: Some(PARENT.into()),
            author: "orch".into(),
            column: "backlog".into(),
            title: "Parent".into(),
            body: "text".into(),
            ..Default::default()
        })
        .await
        .expect("a parent");
    server
        .run_card_reparent(CardReparentParams {
            card_key: KEY.into(),
            author: "orch".into(),
            parent_card_key: PARENT.into(),
            version: None,
        })
        .await
        .expect("put under the parent");
    comment.node_id
}

/// The ids of every board-change line stored on `key`, checked to be there.
async fn stored_lines(rig: &Rig, key: &str, at_least: usize) -> Vec<NodeId> {
    let lines = lines_of(rig, key, |_| true).await;
    assert!(
        lines.len() >= at_least,
        "the writers stored the lines under test: {lines:?}"
    );
    lines
}

/// What one card read holds of `lines`: none may be in its thread.
fn assert_thread_holds_none(route: &str, card: &CardDto, lines: &[NodeId]) {
    for entry in &card.comments {
        assert_ne!(entry.kind, "board_change", "{route} carries {entry:?}");
        assert!(
            !lines.iter().any(|line| line.as_str() == entry.node_id),
            "{route} carries the line {}",
            entry.node_id
        );
    }
}

/// The card's own read and both board reads: only the real comment hangs in
/// the thread, and `counts.comments` counts it alone.
#[tokio::test]
async fn board_change_lines_leave_every_thread_read_and_its_counts() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let comment = walk_every_change(&server).await;
    let lines = stored_lines(&rig, KEY, 6).await;

    let card = card_read(&server, KEY).await;
    assert_thread_holds_none("hylla_card_get", &card, &lines);
    assert_eq!(
        card.comments
            .iter()
            .map(|c| c.node_id.as_str())
            .collect::<Vec<_>>(),
        [comment.as_str()]
    );
    assert_eq!(card.counts.comments, 1);
    let bare = server
        .run_card_get(CardGetParams {
            card_id: KEY.into(),
            include_threads: Some(false),
            ..Default::default()
        })
        .await
        .expect("the card without its thread");
    assert_eq!(bare.counts.comments, 1, "counts kept without the thread");

    let whole = server
        .run_board_get(BoardGetParams {
            include_threads: Some(true),
            ..Default::default()
        })
        .await
        .expect("the whole board");
    let named = server
        .run_board_get(BoardGetParams {
            card_ids: Some(vec![KEY.to_owned()]),
            include_threads: Some(true),
            ..Default::default()
        })
        .await
        .expect("one card by key");
    for (route, board) in [
        ("hylla_board_get", &whole),
        ("hylla_board_get with card_ids", &named),
    ] {
        let card = board
            .cards
            .iter()
            .find(|card| card.card_id == KEY)
            .unwrap_or_else(|| panic!("{route} reads the card"));
        assert_thread_holds_none(route, card, &lines);
        assert_eq!(card.comments.len(), 1, "{route}");
        assert_eq!(card.counts.comments, 1, "{route}");
    }

    // Each line is still one entry an id names.
    for line in &lines {
        assert_eq!(
            entry_read(&server, line).await.entry.entry.kind,
            "board_change"
        );
    }
}

/// An agent edits the title and text of a card it made, then its text alone:
/// each edit's line is the card's history, and no card read's thread or
/// `counts.comments` holds it, so the real comment stays the only one.
#[tokio::test]
async fn an_edits_line_leaves_every_thread_read_and_its_counts() {
    let mut rig = Rig::with_maker("orch").await;
    let server = rig.server(None).await;
    let comment = server
        .run_card_comment(CardCommentParams {
            card_key: Some(KEY.into()),
            author: Some("orch".into()),
            body: NOTE.into(),
            notify: Some(false),
            ..CardCommentParams::default()
        })
        .await
        .expect("a real comment")
        .node_id;
    for (title, body) in [
        (Some("Renamed"), Some("new words")),
        (None, Some("newer words")),
    ] {
        server
            .run_card_edit(CardEditParams {
                card_key: KEY.into(),
                author: "orch".into(),
                version: None,
                title: title.map(Into::into),
                body: body.map(Into::into),
                links: None,
                to: None,
                editors: None,
                make_project_owned: false,
            })
            .await
            .expect("the maker's edit");
    }
    let lines = stored_lines(&rig, KEY, 2).await;

    let card = card_read(&server, KEY).await;
    assert_thread_holds_none("hylla_card_get", &card, &lines);
    assert_eq!(
        card.comments
            .iter()
            .map(|c| c.node_id.as_str())
            .collect::<Vec<_>>(),
        [comment.as_str()]
    );
    assert_eq!(card.counts.comments, 1);
    let bare = server
        .run_card_get(CardGetParams {
            card_id: KEY.into(),
            include_threads: Some(false),
            ..Default::default()
        })
        .await
        .expect("the card without its thread");
    assert_eq!(bare.counts.comments, 1, "counts kept without the thread");
    let board = server
        .run_board_get(BoardGetParams {
            card_ids: Some(vec![KEY.to_owned()]),
            include_threads: Some(true),
            ..Default::default()
        })
        .await
        .expect("one card by key");
    let listed = board
        .cards
        .iter()
        .find(|card| card.card_id == KEY)
        .expect("hylla_board_get reads the card");
    assert_thread_holds_none("hylla_board_get", listed, &lines);
    assert_eq!(listed.counts.comments, 1);

    let actions: Vec<_> = read_history(&server, KEY)
        .await
        .board_changes
        .iter()
        .filter_map(|l| l.change.as_ref().map(|c| c["action"].clone()))
        .collect();
    assert_eq!(
        actions,
        [serde_json::json!("edited"), serde_json::json!("edited")],
        "each edit is one line of history"
    );
}

/// The card's history returns every line, oldest first, each as its entry read
/// gives it, with its recorded change.
#[tokio::test]
async fn board_change_lines_are_in_the_cards_history_oldest_first() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    walk_every_change(&server).await;
    let lines = stored_lines(&rig, KEY, 6).await;

    let history = read_history(&server, KEY).await;
    let actions: Vec<String> = history
        .board_changes
        .iter()
        .map(|line| {
            line.change
                .as_ref()
                .and_then(|c| c["action"].as_str())
                .unwrap_or_else(|| panic!("a line with no change: {line:?}"))
                .to_owned()
        })
        .collect();
    assert_eq!(
        actions,
        [
            "moved",
            "pinned",
            "styled",
            "archived",
            "restored",
            "reparented"
        ]
    );
    let mut named: Vec<&str> = history
        .board_changes
        .iter()
        .map(|l| l.node_id.as_str())
        .collect();
    named.sort_unstable();
    let mut stored: Vec<&str> = lines.iter().map(NodeId::as_str).collect();
    stored.sort_unstable();
    assert_eq!(named, stored, "every stored line and nothing else");
    for line in &history.board_changes {
        let by_id = entry_read(&server, &parse_node_id(line.node_id.clone()))
            .await
            .entry
            .entry;
        assert_eq!(line.kind, "board_change");
        assert_eq!(line.author, "orch");
        assert!(line.sent_at.is_some(), "{line:?}");
        assert_eq!(
            (&line.body, &line.change),
            (&by_id.body, &by_id.change),
            "history reads the line as its entry read does"
        );
    }
}

/// A word only a board-change line holds finds no card, for an agent or for
/// the person, in whole or as the start of a word, though the stored lines say
/// each word. A card a real comment matches lists only that comment as its
/// reason, on both searches.
#[tokio::test]
async fn board_change_lines_are_never_a_search_match_for_an_agent() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let comment = walk_every_change(&server).await;
    let lines = stored_lines(&rig, KEY, 6).await;
    let mut said = String::new();
    for line in &lines {
        said.push_str(
            &rig.witness
                .node(line)
                .await
                .expect("line")
                .body
                .to_lowercase(),
        );
        said.push('\n');
    }

    let person = |word: &str| {
        let query = hylla_work::BoardSearch {
            query: Some(hylla_work::BoardQuery::Keyword(word.into())),
            ..Default::default()
        };
        let witness = &rig.witness;
        async move {
            witness
                .search_board(&query, None)
                .await
                .expect("the person's search")
        }
    };
    for word in ["teal", "blocked", "Blocke", "pinned"] {
        assert!(
            said.contains(&word.to_lowercase()),
            "control: a stored line says {word}: {said}"
        );
        let found = search(&server, word).await;
        assert!(found.cards.is_empty(), "{word}: {:?}", found.cards);
        assert_eq!(
            found.matched,
            crate::tools::board_search::MatchCountDto::Exactly(0),
            "{word}"
        );
        let theirs = person(word).await;
        assert!(theirs.cards.is_empty(), "person {word}: {:?}", theirs.cards);
        assert_eq!(
            theirs.matched,
            hylla_work::MatchCount::Exactly(0),
            "person {word}"
        );
    }

    let found = search_hits(&server, KEY, "pelican teal blocked").await;
    assert_eq!(found, [(comment.clone(), "comment".to_owned())]);
    let theirs: Vec<String> = person("pelican teal blocked")
        .await
        .cards
        .iter()
        .flat_map(|card| &card.reasons)
        .map(|reason| reason.node.to_string())
        .collect();
    assert_eq!(
        theirs,
        [comment],
        "the person's search finds the comment alone"
    );
}

/// What the card's private era hid from its thread stays hidden in its history:
/// each line reads there as its entry read gives it, and no name taken off in
/// Drafts, nor a place inside Drafts, is in the reply.
#[tokio::test]
async fn board_change_history_reveals_nothing_a_private_era_hid() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person.born_in("other", "drafts", "text").await;
    person
        .made("hush", "Hush", "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("hush", &[KEPT, BRIEFLY_ADDED]).await;
    person.send_to("hush", &[KEPT]).await;
    person.place("hush", "drafts", 1).await;
    person.move_to("hush", "ready").await;
    let lines = stored_lines(&rig, "hush", 4).await;
    let mut stored = String::new();
    for line in &lines {
        stored.push_str(&format!(
            "{:?}",
            rig.witness.node(line).await.expect("line").change
        ));
    }
    for name in [DROPPED, BRIEFLY_ADDED] {
        assert!(stored.contains(name), "the fixture stores {name}: {stored}");
    }
    assert!(
        stored.contains("Reordered"),
        "the fixture stores a private place: {stored}"
    );

    let history = read_history(&server, "hush").await;
    assert_eq!(history.board_changes.len(), lines.len());
    let reply = serde_json::to_string(&history).expect("json");
    for name in [DROPPED, BRIEFLY_ADDED] {
        assert!(!reply.contains(name), "history returned {name}: {reply}");
    }
    for line in &history.board_changes {
        let by_id = entry_read(&server, &parse_node_id(line.node_id.clone()))
            .await
            .entry
            .entry;
        assert_eq!((&line.body, &line.change), (&by_id.body, &by_id.change));
        if let Some(change) = &line.change
            && change["action"] == "reordered"
        {
            assert!(
                change.get("column").is_none() && change.get("position").is_none(),
                "a place inside Drafts: {change}"
            );
        }
    }
}

/// Lines a writer stored before this serve started read the same way: out of
/// the thread, its count and search, and in the history.
#[tokio::test]
async fn board_change_lines_stored_before_the_serve_started_are_hidden_alike() {
    let mut rig = Rig::new().await;
    {
        let person = Person::of(&rig);
        person.move_to(KEY, "ready").await;
        person.pin(KEY).await;
    }
    let lines = stored_lines(&rig, KEY, 2).await;
    let server = rig.server(None).await;

    let card = card_read(&server, KEY).await;
    assert_thread_holds_none("hylla_card_get", &card, &lines);
    assert!(card.comments.is_empty(), "{:?}", card.comments);
    assert_eq!(card.counts.comments, 0);
    let found = search(&server, "ready").await;
    assert!(found.cards.is_empty(), "{:?}", found.cards);
    let history = read_history(&server, KEY).await;
    let actions: Vec<_> = history
        .board_changes
        .iter()
        .filter_map(|l| l.change.as_ref().map(|c| c["action"].clone()))
        .collect();
    assert_eq!(
        actions,
        [serde_json::json!("moved"), serde_json::json!("pinned")]
    );
    assert!(
        history
            .board_changes
            .iter()
            .all(|l| l.author == hylla_work::DEVELOPER),
        "{:?}",
        history.board_changes
    );
}

/// An agent deletes a changed card with the thread its card read showed: the
/// lines are no part of that thread, and they go with the card.
#[tokio::test]
async fn a_changed_card_is_deleted_with_the_thread_its_read_showed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let comment = walk_every_change(&server).await;
    let lines = stored_lines(&rig, KEY, 6).await;

    let card = card_read(&server, KEY).await;
    let thread: Vec<String> = card.comments.iter().map(|c| c.node_id.clone()).collect();
    assert_eq!(
        thread,
        [comment],
        "control: the read shows the comment alone"
    );
    let out = server
        .run_card_delete(CardDeleteParams {
            card_key: KEY.into(),
            version: card.version,
            thread,
        })
        .await
        .expect("the delete of a changed card");
    for line in &lines {
        assert!(
            out.nodes_closed.iter().any(|id| id == line.as_str()),
            "the line {line} goes with its card: {:?}",
            out.nodes_closed
        );
    }
}

/// The lines stand in for no real entry: a thread that names every line and
/// leaves the real comment out is refused, and one that names the lines beside
/// the comment is accepted.
#[tokio::test]
async fn a_delete_naming_lines_still_needs_every_real_entry() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let comment = walk_every_change(&server).await;
    let lines: Vec<String> = stored_lines(&rig, KEY, 6)
        .await
        .iter()
        .map(ToString::to_string)
        .collect();

    let card = card_read(&server, KEY).await;
    let refused = server
        .run_card_delete(CardDeleteParams {
            card_key: KEY.into(),
            version: card.version.clone(),
            thread: lines.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "thread-not-as-read", "{refused:?}");
    assert_eq!(
        card_read(&server, KEY).await.comments.len(),
        1,
        "nothing went"
    );

    let mut named = lines;
    named.push(comment);
    server
        .run_card_delete(CardDeleteParams {
            card_key: KEY.into(),
            version: card.version,
            thread: named,
        })
        .await
        .expect("the lines named beside the comment");
}
