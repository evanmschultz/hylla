//! What an agent may see is read from settings.db, so a serve that cannot read
//! it, or a column it does not declare, must hide rather than show. Cards:
//! sight-without-settings-db-no-private-2026-11-08 and
//! workdb-moved-without-settings-private-columns-lost-2026-11-08.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_settings::SettingsDb;
use hylla_work::DeclaredColumns;

use super::*;
use crate::ScopeBinding;
use crate::tools::board_search::BoardSearchParams;

/// The person's own card. Its words are what the search below asks for, so a
/// search that does not withhold it returns it.
const SECRET: &str = "secret";
/// An open card beside it, so a read that returns nothing at all is told apart
/// from one that withholds.
const OPEN: &str = "open";
const WORD: &str = "heron";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    cascade
}

/// A work.db with the person's card in `private_column` and an open card in
/// `backlog`. The card is written past settings.db, as a work.db carried from
/// another data dir holds it, so nothing here depends on what settings.db says.
async fn work_with(dir: &tempfile::TempDir, private_column: &str) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("work.db");
    let columns = DeclaredColumns::new([private_column, "backlog"]).expect("columns");
    for (key, column) in [(SECRET, private_column), (OPEN, "backlog")] {
        work.create_card(
            NewCard {
                key: key.to_owned(),
                author: Author::new("developer").expect("author"),
                title: format!("the {WORD} {key}"),
                column: column.to_owned(),
                body: format!("the {WORD} card {key}"),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("card");
    }
    work
}

/// An unpinned serve, the orchestrator agent's, over `work`, given settings.db
/// only when `settings` is set.
async fn serve(work: WorkGraph, settings: Option<SettingsDb>) -> HyllaServer {
    let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("corpus");
    let server = HyllaServer::new(ScopeBinding::unrestricted(), std::sync::Arc::new(corpus))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        .with_work(work)
        .with_board_cascade(cascade());
    match settings {
        Some(settings) => server.with_settings(settings),
        None => server,
    }
}

/// A serve with no settings.db over a board whose card sits in `drafts`.
async fn drafts_without_settings(dir: &tempfile::TempDir) -> HyllaServer {
    serve(work_with(dir, "drafts").await, None).await
}

fn refused_code(refused: impl Into<rmcp::ErrorData>) -> serde_json::Value {
    refused.into().data.expect("a typed refusal")["hylla_error"].clone()
}

/// Without settings.db the serve cannot know which columns are the person's,
/// so it refuses the read rather than treat every column as open.
#[tokio::test]
async fn hylla_card_get_without_settings_refuses_instead_of_showing_every_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = drafts_without_settings(&dir).await;
    let read = server
        .run_card_get(CardGetParams {
            card_id: SECRET.to_owned(),
            include_threads: None,
        })
        .await;
    let refused = read.expect_err("a serve with no settings.db must refuse, not show the draft");
    assert_eq!(refused.code(), "settings-not-configured", "{refused:?}");
    assert_eq!(refused_code(refused), "settings-not-configured");
}

#[tokio::test]
async fn hylla_board_get_without_settings_refuses_instead_of_showing_every_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = drafts_without_settings(&dir).await;
    let read = server.run_board_get(BoardGetParams::default()).await;
    let refused = read.expect_err("a serve with no settings.db must refuse, not list the draft");
    assert_eq!(refused.code(), "settings-not-configured", "{refused:?}");
}

#[tokio::test]
async fn hylla_board_search_without_settings_refuses_instead_of_showing_every_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = drafts_without_settings(&dir).await;
    let found = server
        .run_board_search(BoardSearchParams {
            query: Some(WORD.to_owned()),
            ..BoardSearchParams::default()
        })
        .await;
    let refused = found.expect_err("a serve with no settings.db must refuse, not return the draft");
    assert_eq!(refused_code(refused), "settings-not-configured");
}

/// A write naming a card must refuse a real key and a missing one the same
/// way, or the refusal's code tells which keys exist.
#[tokio::test]
async fn hylla_card_comment_without_settings_refuses_real_and_missing_keys_alike() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = drafts_without_settings(&dir).await;
    let comment = |card_key: &str| CardCommentParams {
        card_key: Some(card_key.to_owned()),
        author: Some("orchestrator".to_owned()),
        body: "a note".to_owned(),
        ..CardCommentParams::default()
    };
    for key in [SECRET, OPEN, "no-such-card"] {
        let refused = server
            .run_card_comment(comment(key))
            .await
            .expect_err("a serve with no settings.db must refuse every card key");
        assert_eq!(
            refused.code(),
            "settings-not-configured",
            "{key}: {refused:?}"
        );
        assert_eq!(refused_code(refused), "settings-not-configured", "{key}");
    }
}

/// `serve`, with a board channel speaking for the orchestrator, over a board
/// whose open card and the person's card in `drafts` are both addressed to it.
async fn pending_serve(dir: &tempfile::TempDir, settings: Option<SettingsDb>) -> HyllaServer {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("work.db");
    let columns = DeclaredColumns::new(["drafts", "backlog"]).expect("columns");
    for (key, column) in [(SECRET, "drafts"), (OPEN, "backlog")] {
        work.create_card(
            NewCard {
                key: key.to_owned(),
                author: Author::new("developer").expect("author"),
                title: format!("the {WORD} {key}"),
                column: column.to_owned(),
                body: format!("the {WORD} card {key}"),
                to: vec!["orchestrator".to_owned()],
            },
            &columns,
        )
        .await
        .expect("card");
    }
    serve(work, settings)
        .await
        .with_board_channel(crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new("orchestrator").expect("author"),
            None,
        ))
}

/// Pending lists what an agent is owed, card by card. Without settings.db
/// the serve cannot say which cards are the person's, so it refuses.
#[tokio::test]
async fn hylla_board_pending_without_settings_refuses_instead_of_listing_every_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = pending_serve(&dir, None).await;
    let refused = server
        .run_board_pending(BoardPendingParams::default())
        .await
        .expect_err("a serve with no settings.db must refuse, not list the draft");
    assert_eq!(refused.code(), "settings-not-configured", "{refused:?}");
    assert_eq!(refused_code(refused), "settings-not-configured");
}

/// The control: beside a settings.db, pending lists the open card and
/// withholds the one in `drafts`, which the shipped board makes the person's.
#[tokio::test]
async fn hylla_board_pending_with_settings_lists_only_open_cards() {
    let dir = tempfile::tempdir().expect("tempdir");
    let settings = SettingsDb::open_in_memory().await.expect("settings.db");
    settings
        .seed_default_board_delivery()
        .await
        .expect("delivery");
    hylla_work::board_columns(&settings).await.expect("columns");
    let server = pending_serve(&dir, Some(settings)).await;
    let pending = server
        .run_board_pending(BoardPendingParams::default())
        .await
        .expect("pending reads beside settings.db");
    let cards: Vec<&str> = pending.items.iter().map(|i| i.card_id.as_str()).collect();
    assert_eq!(cards, vec![OPEN], "{pending:?}");
}

/// The person's recorded decisions move cards before the board holds the move,
/// so not knowing them is not the same as there being none.
#[tokio::test]
async fn decisions_ahead_without_settings_refuses_instead_of_showing_every_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = drafts_without_settings(&dir).await;
    let work = server.work_for("test").expect("work");
    let head = work.head().await.expect("head");
    let ahead = server.decisions_ahead("test", work, &head).await;
    let refused =
        ahead.expect_err("a serve with no settings.db must refuse, not read no decisions");
    assert_eq!(refused.code(), "settings-not-configured", "{refused:?}");
}

/// A column settings.db does not declare may be one the person made private in
/// a settings.db this work.db no longer sits beside, so an agent reads it as
/// private. The person still sees the card, and an open card beside it still
/// reads, so the read is withholding and not merely empty.
#[tokio::test]
async fn a_card_in_an_undeclared_column_reads_as_private_to_agents() {
    let dir = tempfile::tempdir().expect("tempdir");
    let settings = SettingsDb::open_in_memory().await.expect("settings.db");
    settings
        .seed_default_board_search()
        .await
        .expect("board search");
    let declared = hylla_work::board_columns(&settings).await.expect("columns");
    assert!(
        declared.get("vault").is_err(),
        "the column must be undeclared for this test to mean anything"
    );
    assert!(
        declared.get("backlog").is_ok(),
        "the open column is declared"
    );

    let server = serve(work_with(&dir, "vault").await, Some(settings)).await;

    let get = |card_id: &str| CardGetParams {
        card_id: card_id.to_owned(),
        include_threads: None,
    };
    let opened = server
        .run_card_get(get(OPEN))
        .await
        .expect("the open card reads");
    assert_eq!(opened.card_id, OPEN);
    let hidden = server
        .run_card_get(get(SECRET))
        .await
        .expect_err("a card in an undeclared column is not an agent's to read");
    assert_eq!(hidden.code(), "card-not-found", "{hidden:?}");

    let board = server
        .run_board_get(BoardGetParams::default())
        .await
        .expect("board");
    let listed: Vec<&str> = board.cards.iter().map(|c| c.card_id.as_str()).collect();
    assert_eq!(listed, vec![OPEN], "only the open card is listed");
    assert_eq!(
        board.filtered.on_board,
        Some(1),
        "nor is the hidden one counted"
    );

    let found = server
        .run_board_search(BoardSearchParams {
            query: Some(WORD.to_owned()),
            ..BoardSearchParams::default()
        })
        .await
        .expect("search");
    let hits: Vec<&str> = found.cards.iter().map(|c| c.card_id.as_str()).collect();
    assert_eq!(hits, vec![OPEN], "only the open card is found");

    let place = Place::Card {
        column: Some("vault"),
    };
    assert!(
        !Sight::of(Reader::Agent, &declared).sees_place(place),
        "the one access check reads an undeclared column as private to an agent"
    );
    assert!(
        Sight::person().sees_place(place),
        "the person sees every card, whatever its column"
    );
}
