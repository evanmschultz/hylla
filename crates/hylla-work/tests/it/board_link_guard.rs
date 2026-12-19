//! The link-drop guard where every card edit lands: `Board::edit_with_links`, which the MCP
//! edit, the board batch and the desktop's own edit all reach. A card's links say what work
//! it points at, so an edit that drops a link to a card whose work is still open is refused
//! naming that card; one to a Done, Archived or Deferred card passes. `Board::patch` drops a
//! link only by naming its key.
//!
//! A real `work.db` and a real `settings.db`, through the public surface every caller uses.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{BoardSettled, SettingsDb, SettingsError};
use hylla_work::{
    Author, Board, BoardControlError, CardPatch, ItemLinks, NewCard, NewLink, NewLinkTarget,
    WorkGraph, WorkLimits, WorkNode, board_columns,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

struct Stores {
    _dir: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
}

/// A board with `deferred` added and, when `settled` is given, those columns declared
/// settled.
async fn stores_with(settled: Option<&[&str]>) -> Stores {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let work = WorkGraph::open_at(&root.join("work.db"), &cascade())
        .await
        .expect("work.db");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    board_columns(&settings).await.expect("columns");
    settings
        .board_column_add("deferred", Some("Deferred"))
        .await
        .expect("deferred");
    if let Some(columns) = settled {
        settings
            .board_settled_set(&BoardSettled {
                settled_columns: columns.iter().map(|c| (*c).to_owned()).collect(),
            })
            .await
            .expect("settled columns declared");
    }
    Stores {
        _dir: dir,
        work,
        settings,
    }
}

async fn stores() -> Stores {
    stores_with(Some(&["done", "deferred"])).await
}

fn agent() -> Author {
    Author::new("orchestrator").expect("author")
}

async fn card(s: &Stores, key: &str, column: &str) -> WorkNode {
    let columns = board_columns(&s.settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    s.work
        .create_card(
            NewCard {
                key: key.to_owned(),
                author: agent(),
                title: format!("Card {key}"),
                column: column.to_owned(),
                body: format!("text of {key}"),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("card")
}

async fn now(s: &Stores, card: &WorkNode) -> WorkNode {
    s.work.node(&card.id).await.expect("read")
}

fn to(key: &str, target: &WorkNode) -> NewLink {
    NewLink {
        key: key.to_owned(),
        target: NewLinkTarget::Card(target.id.clone()),
    }
}

async fn links(s: &Stores, links: Vec<NewLink>) -> ItemLinks {
    ItemLinks {
        links,
        names: s.settings.board_names().await.expect("names"),
    }
}

/// A source card linking one card per way its work can stand.
struct Linked {
    source: WorkNode,
    open: WorkNode,
    done: WorkNode,
    archived: WorkNode,
    deferred: WorkNode,
}

async fn linked(s: &Stores, board: &Board<'_>, limits: &WorkLimits) -> Linked {
    let open = card(s, "open-card", "backlog").await;
    let done = card(s, "done-card", "done").await;
    let archived = card(s, "archived-card", "backlog").await;
    let deferred = card(s, "deferred-card", "deferred").await;
    board
        .archive(
            &archived,
            &Author::new(hylla_work::DEVELOPER).expect("author"),
            true,
        )
        .await
        .expect("archive");
    let source = card(s, "source", "backlog").await;
    let all = links(
        s,
        vec![
            to("k-open", &open),
            to("k-done", &done),
            to("k-archived", &archived),
            to("k-deferred", &deferred),
        ],
    )
    .await;
    let source = board
        .edit_with_links(
            &source,
            &agent(),
            None,
            Some(
                "[o](./ref/k-open) [d](./ref/k-done) [a](./ref/k-archived) [f](./ref/k-deferred)"
                    .into(),
            ),
            Some(all),
            limits,
        )
        .await
        .expect("links made where none were drop nothing");
    assert_eq!(source.links.len(), 4, "the control");
    Linked {
        source,
        open,
        done,
        archived,
        deferred,
    }
}

/// An edit whose links leave out the one to a card still open is refused naming that card
/// and no settled one, as is one clearing every link; nothing is written. Leaving out the
/// Done, Archived and Deferred cards' links passes.
#[tokio::test]
async fn an_edit_dropping_a_link_to_an_open_card_is_refused_naming_it() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let l = linked(&s, &board, &limits).await;
    let before = s.work.high_water().await.expect("mark");

    for (kept, what) in [
        (
            vec![
                to("k-done", &l.done),
                to("k-archived", &l.archived),
                to("k-deferred", &l.deferred),
            ],
            "every link but the open one",
        ),
        (Vec::new(), "no links at all"),
    ] {
        let refused = board
            .edit_with_links(
                &now(&s, &l.source).await,
                &agent(),
                None,
                Some("text resent".to_owned()),
                Some(links(&s, kept).await),
                &limits,
            )
            .await
            .expect_err(what);
        assert!(
            matches!(refused, BoardControlError::LinkDropOpen { .. }),
            "{what}: {refused:?}"
        );
        let said = refused.to_string();
        assert!(said.contains("open-card"), "{what}: names the card: {said}");
        for settled in ["done-card", "archived-card", "deferred-card"] {
            assert!(
                !said.contains(settled),
                "{what}: names only open cards: {said}"
            );
        }
        assert_eq!(
            s.work.high_water().await.expect("mark"),
            before,
            "{what}: nothing written"
        );
    }

    let kept = board
        .edit_with_links(
            &now(&s, &l.source).await,
            &agent(),
            None,
            Some("text resent [o](./ref/k-open)".to_owned()),
            Some(links(&s, vec![to("k-open", &l.open)]).await),
            &limits,
        )
        .await
        .expect("dropping the settled cards' links passes");
    assert_eq!(kept.links.len(), 1, "{:?}", kept.links);
    assert_eq!(kept.links[0].key, "k-open");
}

/// A card's work closing is what lets its link go: refused while open, the same drop passes
/// once the target is moved to Done.
#[tokio::test]
async fn the_same_drop_passes_once_the_target_is_done() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let l = linked(&s, &board, &limits).await;
    async fn clear(
        s: &Stores,
        board: &Board<'_>,
        source: &WorkNode,
        limits: &WorkLimits,
    ) -> Result<WorkNode, BoardControlError> {
        board
            .edit_with_links(
                &now(s, source).await,
                &agent(),
                None,
                Some("cleared".into()),
                Some(links(s, Vec::new()).await),
                limits,
            )
            .await
    }
    clear(&s, &board, &l.source, &limits)
        .await
        .expect_err("the control: open");
    board
        .place_outcome(
            &now(&s, &l.open).await,
            &Author::new(hylla_work::DEVELOPER).expect("author"),
            "done",
            None,
        )
        .await
        .expect("done");
    let cleared = clear(&s, &board, &l.source, &limits)
        .await
        .expect("every target settled");
    assert!(cleared.links.is_empty(), "{:?}", cleared.links);
}

/// A board that declares no settled columns cannot judge a dropped card link, so the edit
/// is refused loudly as undeclared, never let through.
#[tokio::test]
async fn a_drop_on_a_board_declaring_no_settled_columns_is_refused_as_undeclared() {
    let s = stores_with(None).await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let target = card(&s, "target", "done").await;
    let source = card(&s, "source", "backlog").await;
    let source = board
        .edit_with_links(
            &source,
            &agent(),
            None,
            Some("[target](./ref/k)".into()),
            Some(links(&s, vec![to("k", &target)]).await),
            &limits,
        )
        .await
        .expect("the control: adding drops nothing, so no declaration is read");
    let refused = board
        .edit_with_links(
            &source,
            &agent(),
            None,
            None,
            Some(links(&s, Vec::new()).await),
            &limits,
        )
        .await
        .expect_err("no declaration");
    assert!(
        matches!(
            &refused,
            BoardControlError::Settings(e) if matches!(**e, SettingsError::Undeclared { .. })
        ),
        "{refused:?}"
    );
}

/// `patch` drops a link to an open card when it names the key, and keeps every other link
/// exactly as stored.
#[tokio::test]
async fn a_patch_naming_the_key_drops_a_link_to_an_open_card() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let l = linked(&s, &board, &limits).await;
    let patched = board
        .patch(
            &now(&s, &l.source).await,
            &agent(),
            CardPatch {
                body: Some("[d](./ref/k-done) [a](./ref/k-archived) [f](./ref/k-deferred)".into()),
                links_remove: vec!["k-open".to_owned()],
                ..CardPatch::default()
            },
            &limits,
        )
        .await
        .expect("named, so it goes");
    assert_eq!(patched.links, l.source.links[1..].to_vec());
}

/// An edit of the text alone keeps every link and is never refused by the guard.
#[tokio::test]
async fn a_text_edit_with_links_untouched_passes() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let l = linked(&s, &board, &limits).await;
    let edited = board
        .edit(
            &now(&s, &l.source).await,
            &agent(),
            None,
            Some(format!("new words {}", l.source.body)),
            &limits,
        )
        .await
        .expect("a text edit");
    assert_eq!(edited.links, l.source.links);
}

/// The guard looks up the target of each link an edit drops, never every link the card
/// holds, so its cost does not grow with a card's links. On a card of 100 links, dropping
/// one must read about what resending all 100 reads; a guard reading every stored link's
/// target reads about 100 rows more.
///
/// The count is the file reader's own payload rows. It leaves out reads made inside the
/// write through the writer connection; the control proves the counter sees a lookup made
/// through the reader.
#[tokio::test]
async fn the_guard_looks_up_only_the_dropped_keys() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let mut targets = Vec::new();
    for i in 0..99 {
        targets.push(card(&s, &format!("open-{i:03}"), "backlog").await);
    }
    targets.push(card(&s, "done-target", "done").await);
    let source = card(&s, "source", "backlog").await;
    let keyed = |skip: Option<usize>| -> Vec<NewLink> {
        targets
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != skip)
            .map(|(i, t)| to(&format!("k-{i:03}"), t))
            .collect()
    };
    let words = |n| {
        (0..n)
            .map(|i| format!(" [link](./ref/k-{i:03})"))
            .collect::<String>()
    };
    let rows = || {
        s.work
            .reader_payload_row_count()
            .expect("the file's counter")
    };

    let before = rows();
    s.work.node(&targets[0].id).await.expect("read");
    assert!(
        rows() > before,
        "the control: the counter sees one card read"
    );

    board
        .edit_with_links(
            &source,
            &agent(),
            None,
            Some(words(100)),
            Some(links(&s, keyed(None)).await),
            &limits,
        )
        .await
        .expect("links made where none were");

    let resend_links = links(&s, keyed(None)).await;
    let current = now(&s, &source).await;
    let before = rows();
    board
        .edit_with_links(
            &current,
            &agent(),
            None,
            Some(format!("resent, every link kept{}", words(100))),
            Some(resend_links),
            &limits,
        )
        .await
        .expect("a resend drops nothing");
    let resend = rows() - before;

    // The last target is in Done, so dropping its link passes.
    let drop_links = links(&s, keyed(Some(99))).await;
    let current = now(&s, &source).await;
    let before = rows();
    let dropped = board
        .edit_with_links(
            &current,
            &agent(),
            None,
            Some(format!("resent, one link dropped{}", words(99))),
            Some(drop_links),
            &limits,
        )
        .await
        .expect("dropping a done card's link passes");
    let one_drop = rows() - before;
    assert_eq!(dropped.links.len(), 99, "the control: one link went");
    eprintln!("edit_with_links resend payload_rows={resend} one drop payload_rows={one_drop}");
    assert!(
        one_drop <= resend + 2,
        "the guard read {one_drop} rows for one dropped key, a resend {resend}"
    );
}

#[tokio::test]
async fn mismatched_link_keys_refuse_the_whole_edit() {
    let s = stores().await;
    let board = Board::new(&s.work, &s.settings);
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let source = card(&s, "source", "backlog").await;
    let target = card(&s, "target", "done").await;
    let before = s.work.high_water().await.expect("mark");
    let err = board
        .edit_with_links(
            &source,
            &agent(),
            None,
            Some("[z](./ref/z) [a](./ref/a) [z](./ref/z)".into()),
            Some(links(&s, vec![to("c", &target), to("b", &target)]).await),
            &limits,
        )
        .await
        .expect_err("mismatched keys")
        .to_string();
    assert!(err.contains("Missing from links: a, z. Missing from text: b, c. Add the missing links or references, or remove the unmatched ones."), "{err}");
    assert_eq!(s.work.high_water().await.expect("mark"), before);
    assert_eq!(now(&s, &source).await.uuid, source.uuid);
}

#[tokio::test]
async fn the_writer_not_the_maker_determines_whether_an_edit_must_match() {
    let s = stores().await;
    s.settings
        .setting_set(
            hylla_settings::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases":{"developer":"owner"}}),
        )
        .await
        .unwrap();
    let target = card(&s, "target", "done").await;
    let mut s = s;
    s.work = s.work.with_author_ids(s.settings.clone());
    let work = &s.work;
    let columns = board_columns(&s.settings)
        .await
        .unwrap()
        .declared()
        .unwrap();
    for maker in ["developer", "builder"] {
        for writer in ["builder", "developer", "owner"] {
            let (made, _) = work
                .create_card_with_links(
                    NewCard {
                        key: format!("{maker}-{writer}"),
                        title: "Linked".into(),
                        author: Author::new(maker).unwrap(),
                        column: "backlog".into(),
                        body: "[target](./ref/k)".into(),
                        to: vec![],
                    },
                    &columns,
                    vec![],
                    links(&s, vec![to("k", &target)]).await,
                )
                .await
                .unwrap();
            let by = Author::new(writer).unwrap();
            let board_edit = maker == writer || (maker == "developer" && writer == "owner");
            let result = if board_edit {
                Board::new(work, &s.settings)
                    .edit(
                        &made,
                        &by,
                        None,
                        Some("plain".into()),
                        &WorkLimits::resolve(&cascade()).unwrap(),
                    )
                    .await
                    .map_err(|e| e.to_string())
            } else {
                work.revise(&made, by, "plain")
                    .await
                    .map_err(|e| e.to_string())
            };
            if writer == "builder" {
                assert!(result.unwrap_err().contains("Missing from text: k."));
                assert_eq!(work.node(&made.id).await.unwrap().uuid, made.uuid);
            } else {
                let edited = result.expect("the person's text-only edit");
                assert_eq!(edited.body, "plain");
                if board_edit {
                    assert!(
                        edited.links.is_empty(),
                        "board save kept the deleted reference"
                    );
                } else {
                    // Raw revisions do not go through the board editor.
                    assert_eq!(edited.links, made.links);
                }
            }
        }
    }
}
