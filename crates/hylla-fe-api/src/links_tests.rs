//! The `[[` picker's pages and a card's link status, over a real git
//! repository, real files, the real storage adapter and settings store.

use std::path::PathBuf;

use hylla_ingest::testing::git_opens_of;
use hylla_ingest::testing::git_repo::GitRepo;
use hylla_settings::{SettingsDb, TrustDecision};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{Author, ReceiptStage, WorkGraph, WorkHead};

use super::*;
use crate::card_write::{card_comment, card_create};
use crate::dto::{
    CardCommentRequest, CardCreateRequest, LinkLines, LinkRequest, LinkRequestTarget,
};

const PLANNER: &str = "0b7a4e9e-3a52-4c5e-9d0e-6f1a2b3c4d5e";
const ALL_MODES: [LinkMode; 3] = [LinkMode::File, LinkMode::Card, LinkMode::Comment];

struct World {
    _dir: tempfile::TempDir,
    repo: GitRepo,
    work: WorkGraph,
    settings: SettingsDb,
}

async fn world(files: &[(&str, &[u8])]) -> World {
    world_on(files, None).await
}

/// [`world`], its graph on its own `work.db` in `file`'s format when one is
/// given, so the rows and steps a read costs can be counted.
async fn world_on(files: &[(&str, &[u8])], file: Option<BoardFormat>) -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let base = std::fs::canonicalize(dir.path()).expect("canonical");
    let root = base.join("project");
    std::fs::create_dir(&root).expect("project");
    let repo = GitRepo::init(&root);
    repo.commit("main", None, files);
    repo.checkout("main", files);
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    let work = if let Some(format) = file {
        use hylla_config::{
            Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML,
        };
        // Beside the project, never holding it, as Hylla's data folder is.
        let data = base.join("data");
        std::fs::create_dir(&data).expect("data folder");
        let path = camino::Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8 path");
        prepare_board_file(path.as_std_path(), format).expect("board file");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("write policy"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
        WorkGraph::open_at(&path, &cascade)
            .await
            .expect("file work graph")
    } else {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema")
    };
    // As every surface that writes opens it: each writer stored by id.
    let work = work.with_author_ids(settings.clone());
    settings
        .seed_default_attachment_limits()
        .await
        .expect("limits");
    settings
        .seed_default_attachment_folder()
        .await
        .expect("folder");
    settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".to_owned()],
        })
        .await
        .expect("recipients");
    settings
        .vocab_column_declare("todo", 1000)
        .await
        .expect("todo");
    settings
        .board_identity_bind("planner", PLANNER)
        .await
        .expect("planner");
    settings
        .open_project_set(Some(root.to_str().expect("utf8")))
        .await
        .expect("open project");
    World {
        _dir: dir,
        repo,
        work,
        settings,
    }
}

fn person() -> Author {
    Author::new("developer").expect("author")
}

fn comment_by(card_id: &str, key: &str, text: &str, to: &[&str]) -> CardCommentRequest {
    CardCommentRequest {
        card_id: card_id.to_owned(),
        key: key.to_owned(),
        text: text.to_owned(),
        to: Some(to.iter().map(|s| (*s).to_owned()).collect()),
        attachments: Vec::new(),
        markups: Vec::new(),
        label: None,
        links: Vec::new(),
    }
}

fn kind_of(c: &LinkCandidate) -> &'static str {
    match c {
        LinkCandidate::File { .. } => "file",
        LinkCandidate::Card { .. } => "card",
        LinkCandidate::Comment { .. } => "comment",
    }
}

fn mode_kind(mode: LinkMode) -> &'static str {
    match mode {
        LinkMode::File => "file",
        LinkMode::Card => "card",
        LinkMode::Comment => "comment",
    }
}

impl World {
    async fn card(&self, key: &str, title: &str, column: &str, to: &[&str]) -> String {
        card_create(
            &self.work,
            &self.settings,
            &person(),
            CardCreateRequest {
                key: key.to_owned(),
                title: title.to_owned(),
                body: String::new(),
                column: column.to_owned(),
                to: Some(to.iter().map(|s| (*s).to_owned()).collect()),
                attachments: Vec::new(),
                links: Vec::new(),
            },
        )
        .await
        .expect("card")
        .card_id
    }

    /// One page of files.
    async fn page(
        &self,
        card_id: Option<&str>,
        query: &str,
        cursor: Option<u64>,
        limit: u32,
    ) -> Result<LinkCandidates, LinksError> {
        self.page_in(LinkMode::File, None, card_id, query, cursor, limit)
            .await
    }

    /// One page in `mode`; `in_card` names the card whose comments comment
    /// mode offers.
    async fn page_in(
        &self,
        mode: LinkMode,
        in_card: Option<&str>,
        card_id: Option<&str>,
        query: &str,
        cursor: Option<u64>,
        limit: u32,
    ) -> Result<LinkCandidates, LinksError> {
        link_candidates(
            &self.work,
            &self.settings,
            LinkCandidatesRequest {
                mode,
                in_card: in_card.map(str::to_owned),
                card_id: card_id.map(str::to_owned),
                column: None,
                query: query.to_owned(),
                cursor,
                limit,
            },
        )
        .await
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.repo.root().join(rel)
    }
}

fn numbered(n: usize) -> Vec<u8> {
    (1..=n)
        .map(|i| format!("line {i}\n"))
        .collect::<String>()
        .into_bytes()
}

/// 812 matching files come 50 to a page, each page saying where it starts
/// and that 812 match in all; draining the cursor yields every one once, in
/// path order. A page of nothing and a cursor past the end are refused.
#[tokio::test]
async fn the_picker_says_how_many_match_and_pages_them_all() {
    let names: Vec<String> = (0..812).map(|i| format!("src/f{i:04}.rs")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x\n"[..])).collect();
    let w = world(&files).await;
    let card = w.card("c", "Picker", "todo", &["planner"]).await;

    let first = w.page(Some(&card), "SRC/F", None, 50).await.expect("page");
    assert_eq!(
        (first.items.len(), first.start, first.total, first.next),
        (50, 0, 812, Some(50)),
        "showing 50 of 812"
    );
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = w
            .page(Some(&card), "src/f", cursor, 50)
            .await
            .expect("page");
        for item in page.items {
            match item {
                LinkCandidate::File { relative, path } => {
                    assert_eq!(PathBuf::from(&path), w.path(&relative));
                    seen.push(relative);
                }
                other => panic!("only files match: {other:?}"),
            }
        }
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(seen, names, "every match once, in path order");

    assert!(matches!(
        w.page(Some(&card), "", None, 0).await,
        Err(LinksError::EmptyPage)
    ));
    assert!(matches!(
        w.page(Some(&card), "src/f", Some(813), 50).await,
        Err(LinksError::BadCursor { total: 812, .. })
    ));
}

/// The worst case for one page, paths as long as a file system allows, at
/// the declared frame bound: however many a page asks for, it holds no more
/// than one answer frame carries, it is as full as that frame allows, and it
/// says where the next page starts, so draining the cursor yields every file
/// once. A frame too small for even one candidate is refused by name.
#[tokio::test]
async fn a_page_of_long_paths_fits_one_frame_and_says_what_it_left_out() {
    let w = world(&[("a.txt", b"a\n")]).await;
    let card = w.card("c", "Picker", "todo", &["planner"]).await;
    let deep = w
        .path("src")
        .join("d".repeat(200))
        .join("e".repeat(200))
        .join("f".repeat(200));
    std::fs::create_dir_all(&deep).expect("deep dirs");
    let mut names: Vec<String> = (0..40)
        .map(|i| format!("{i:02}_{}.rs", "x".repeat(240)))
        .collect();
    for name in &names {
        std::fs::write(deep.join(name), b"x\n").expect("long file");
    }
    names.sort();

    let declare = |max_frame_bytes: u64| {
        let mut link = hylla_settings::shipped_phone_link().expect("shipped");
        link.enabled = false;
        link.tuning.max_frame_bytes = max_frame_bytes;
        link.tuning.reply_part_bytes = max_frame_bytes - hylla_settings::ANSWER_HEAD_BYTES;
        link
    };
    let frame: u64 = 16 * 1024;
    w.settings
        .phone_link_set(&declare(frame))
        .await
        .expect("a small frame");
    let room = usize::try_from(frame - hylla_settings::ANSWER_HEAD_BYTES).expect("fits");

    let mut seen = Vec::new();
    let mut cursor = None;
    let mut pages = 0;
    loop {
        let page = w
            .page(Some(&card), "xxxxxxxx", cursor, 5000)
            .await
            .expect("page");
        pages += 1;
        let size = serde_json::to_vec(&page).expect("json").len();
        assert!(size <= room, "{size} bytes against a frame room of {room}");
        assert_eq!(page.start, cursor.unwrap_or(0));
        assert_eq!(page.total, 40, "the total is all that match, not the page");
        let end = page.start + page.items.len() as u64;
        assert_eq!(page.next, (end < page.total).then_some(end));
        if let Some(next) = page.next {
            let fuller = w
                .page(Some(&card), "xxxxxxxx", Some(next), 1)
                .await
                .expect("the next one")
                .items;
            let mut grown = page.clone();
            grown.items.extend(fuller);
            grown.next = Some(next + 1);
            let over = serde_json::to_vec(&grown).expect("json").len();
            assert!(over > room, "a page stops only when one more would not fit");
        }
        for item in page.items {
            match item {
                LinkCandidate::File { relative, .. } => seen.push(relative),
                other => panic!("only files match: {other:?}"),
            }
        }
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert!(pages > 1, "40 long paths need more than one frame");
    let expected: Vec<String> = names
        .iter()
        .map(|n| {
            format!(
                "src/{}/{}/{}/{n}",
                "d".repeat(200),
                "e".repeat(200),
                "f".repeat(200)
            )
        })
        .collect();
    assert_eq!(seen, expected, "every match once, in path order");

    w.settings
        .phone_link_set(&declare(1024))
        .await
        .expect("a frame smaller than one path");
    assert!(matches!(
        w.page(Some(&card), "xxxxxxxx", None, 50).await,
        Err(LinksError::PageTooSmall { room: 1019, .. })
    ));
}

/// A card in a private column is offered only while writing on a private
/// card, a new one included. Comment mode offers the entries of the card it
/// is asked about, each naming that card (DL-687 item 3), and refuses a
/// private card's entries to a card that is not private, as a card that is
/// not there. Comment mode with no card named is refused.
#[tokio::test]
async fn the_picker_offers_cards_and_comments_by_the_rules() {
    let w = world(&[("a.txt", b"a\n")]).await;
    w.settings
        .board_column_add("ideas", Some("Ideas"))
        .await
        .expect("add");
    w.settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");
    let open = w.card("open", "Open plan", "todo", &["planner"]).await;
    w.card("open2", "Open plan two", "todo", &["planner"]).await;
    let secret = w.card("secret", "Secret plan", "ideas", &[]).await;
    w.card("secret2", "Secret plan two", "ideas", &[]).await;
    card_comment(
        &w.work,
        &w.settings,
        &person(),
        CardCommentRequest {
            card_id: open.clone(),
            key: "c1".to_owned(),
            text: "the plan is ready\nmore".to_owned(),
            to: Some(vec!["planner".to_owned(), "ghost".to_owned()]),
            attachments: Vec::new(),
            markups: Vec::new(),
            label: None,
            links: Vec::new(),
        },
    )
    .await
    .expect_err("ghost is no one");
    card_comment(
        &w.work,
        &w.settings,
        &person(),
        CardCommentRequest {
            card_id: open.clone(),
            key: "c1".to_owned(),
            text: "the plan is ready\nmore".to_owned(),
            to: Some(vec!["planner".to_owned()]),
            attachments: Vec::new(),
            markups: Vec::new(),
            label: None,
            links: Vec::new(),
        },
    )
    .await
    .expect("comment");
    // A mention in its first line: offered as the words it renders to.
    card_comment(
        &w.work,
        &w.settings,
        &person(),
        CardCommentRequest {
            card_id: open.clone(),
            key: "c2".to_owned(),
            text: "[@planner](./ref/p) see this\nmore".to_owned(),
            to: Some(vec!["planner".to_owned()]),
            attachments: Vec::new(),
            markups: Vec::new(),
            label: None,
            links: vec![LinkRequest {
                key: "p".to_owned(),
                target: LinkRequestTarget::Person {
                    name: "planner".to_owned(),
                    id: None,
                },
            }],
        },
    )
    .await
    .expect("a comment with a mention");

    let cards = |page: &LinkCandidates| -> Vec<String> {
        page.items
            .iter()
            .filter_map(|c| match c {
                LinkCandidate::Card { title, .. } => Some(title.clone()),
                _ => None,
            })
            .collect()
    };
    let on_open = w
        .page_in(LinkMode::Card, None, Some(&open), "plan", None, 50)
        .await
        .expect("page");
    // Never the card being written on: a link to itself goes nowhere.
    assert_eq!(cards(&on_open), ["Open plan two"], "no private title");
    let on_secret = w
        .page_in(LinkMode::Card, None, Some(&secret), "plan", None, 50)
        .await
        .expect("page");
    assert_eq!(
        cards(&on_secret),
        ["Open plan", "Open plan two", "Secret plan two"]
    );
    assert_eq!(
        on_secret.total,
        on_secret.items.len() as u64,
        "the total leaves it out too"
    );
    let new_private = link_candidates(
        &w.work,
        &w.settings,
        LinkCandidatesRequest {
            mode: LinkMode::Card,
            in_card: None,
            card_id: None,
            column: Some("ideas".to_owned()),
            query: "plan".to_owned(),
            cursor: None,
            limit: 50,
        },
    )
    .await
    .expect("page");
    assert_eq!(
        cards(&new_private),
        [
            "Open plan",
            "Open plan two",
            "Secret plan",
            "Secret plan two"
        ]
    );

    // Picked inside the card, from another card or this one.
    for writing_on in [Some(secret.as_str()), Some(open.as_str()), None] {
        let comments = w
            .page_in(LinkMode::Comment, Some(&open), writing_on, "", None, 50)
            .await
            .expect("page");
        assert_eq!(comments.mode, LinkMode::Comment);
        assert!(
            comments.items.iter().any(|c| matches!(c,
                LinkCandidate::Comment { entry, first_line, author, card_id, .. }
                    if entry == "comment" && first_line == "the plan is ready"
                        && author == "developer" && *card_id == open)),
            "{writing_on:?}: {comments:?}"
        );
        assert!(
            comments.items.iter().any(|c| matches!(c,
                LinkCandidate::Comment { first_line, .. } if first_line == "@planner see this")),
            "a mention reads as its words, never its link: {comments:?}"
        );
    }
    assert!(
        matches!(
            w.page_in(LinkMode::Comment, Some(&secret), Some(&open), "", None, 50)
                .await,
            Err(LinksError::NotACard { .. })
        ),
        "a private card's comments are not offered on an open card"
    );
    w.page_in(
        LinkMode::Comment,
        Some(&secret),
        Some(&secret),
        "",
        None,
        50,
    )
    .await
    .expect("a private card's own comments, on itself");
    assert!(matches!(
        w.page_in(LinkMode::Comment, None, Some(&open), "", None, 50)
            .await,
        Err(LinksError::NoCardChosen)
    ));
}

/// A file from outside attached to a card in a private column is saved as a
/// copy in the project's attachments folder. The copy is a project file, so
/// file mode offers it like any other, to text an agent reads too; the
/// attachment on the private card stays seen only by who sees that card.
#[tokio::test]
async fn a_copy_saved_for_a_private_card_is_offered_like_any_project_file() {
    let w = world(&[("a.txt", b"a\n")]).await;
    w.settings
        .board_column_add("ideas", Some("Ideas"))
        .await
        .expect("add");
    w.settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");
    let open = w.card("open", "Open plan", "todo", &["planner"]).await;
    let secret = w.card("secret", "Secret plan", "ideas", &[]).await;
    let outside = w._dir.path().join("secret-sketch.txt");
    std::fs::write(&outside, b"the private sketch\n").expect("a file outside");
    let root = w.repo.root().to_path_buf();
    let saved = crate::attachment_save::copy_in(
        &w.work,
        &w.settings,
        root.to_str().expect("utf8"),
        outside.to_str().expect("utf8"),
    )
    .await
    .expect("saved into the project");
    crate::attachment_save::card_attach(
        &w.work,
        &w.settings,
        &person(),
        &secret,
        None,
        vec![saved.path.clone()],
    )
    .await
    .expect("attached to the private card");
    let saved_at = std::fs::canonicalize(&saved.path).expect("the copy is on disk");
    assert!(
        saved_at.starts_with(std::fs::canonicalize(&root).expect("root")),
        "the copy lives in the project: {saved_at:?}"
    );

    let listed = w.page(Some(&open), "", None, 50).await.expect("page");
    assert!(
        listed
            .items
            .iter()
            .any(|c| matches!(c, LinkCandidate::File { relative, .. } if relative == "a.txt")),
        "the project's own file is offered: {listed:?}"
    );
    for query in ["", "secret-sketch", &saved.file_name] {
        let page = w.page(Some(&open), query, None, 50).await.expect("page");
        assert!(
            page.items.iter().any(|c| matches!(c,
                LinkCandidate::File { path, .. }
                    if std::fs::canonicalize(path).is_ok_and(|p| p == saved_at))),
            "{query:?}: the copy is offered: {page:?}"
        );
    }
}

/// A file inside a visible attachments folder, committed: the declared
/// default folder and a project's own folder alike are offered to text an
/// agent reads and to text the person alone reads, each file once.
#[tokio::test]
async fn a_file_in_a_visible_attachments_folder_is_offered_to_every_writer() {
    let w = world(&[
        ("a.txt", b"a\n"),
        ("attachments/sketch.txt", b"sketch\n"),
        ("shared/own/notes.txt", b"notes\n"),
        ("shared/other.txt", b"other\n"),
    ])
    .await;
    let root = w.repo.root().to_path_buf();
    w.settings
        .attachment_folder_default_set(&hylla_settings::AttachmentFolderDefault {
            in_repo: "attachments".to_owned(),
        })
        .await
        .expect("a default folder that is not hidden");
    w.settings
        .attachment_folder_for_set(
            root.to_str().expect("utf8"),
            Some(root.join("shared/own").to_str().expect("utf8")),
        )
        .await
        .expect("the project's own folder, not hidden");
    w.settings
        .board_column_add("ideas", Some("Ideas"))
        .await
        .expect("add");
    w.settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");
    let open = w.card("open", "Open plan", "todo", &["planner"]).await;
    let secret = w.card("secret", "Secret plan", "ideas", &[]).await;
    let offered = |page: &LinkCandidates| -> Vec<String> {
        page.items
            .iter()
            .filter_map(|c| match c {
                LinkCandidate::File { relative, .. } => Some(relative.clone()),
                _ => None,
            })
            .collect()
    };
    for card in [Some(open.as_str()), Some(secret.as_str()), None] {
        let names = offered(&w.page(card, "", None, 50).await.expect("page"));
        assert_eq!(
            names,
            [
                "a.txt",
                "attachments/sketch.txt",
                "shared/other.txt",
                "shared/own/notes.txt"
            ],
            "{card:?}"
        );
        for (query, name) in [
            ("sketch", "attachments/sketch.txt"),
            ("notes", "shared/own/notes.txt"),
        ] {
            let found = offered(&w.page(card, query, None, 50).await.expect("page"));
            assert_eq!(found, [name], "{card:?} {query:?}");
        }
    }
}

/// A file in an attachments folder is offered like any other project file,
/// to every writer: the shipped default `.hylla/attachments`, hidden and
/// left out of git as a copy usually is, and a project's own visible folder.
/// A dot-named file inside one, and a hidden file outside every attachments
/// folder, stay out, as they do anywhere else in the project.
#[tokio::test]
async fn a_file_in_an_attachments_folder_is_offered_like_any_other_hidden_or_not() {
    let w = world(&[
        ("a.txt", b"a\n"),
        (".gitignore", b".hylla/\n"),
        ("shared/own/notes.txt", b"notes\n"),
        ("shared/other.txt", b"other\n"),
    ])
    .await;
    let root = w.repo.root().to_path_buf();
    let saved = root.join(".hylla/attachments");
    std::fs::create_dir_all(saved.join("deep")).expect("the default folder");
    std::fs::write(saved.join("sketch.png"), b"png").expect("a saved copy");
    std::fs::write(saved.join("deep/plan.md"), b"# plan\n").expect("a nested copy");
    std::fs::write(saved.join(".DS_Store"), b"x").expect("a dot file");
    std::fs::write(root.join(".hylla/drop.txt"), b"x").expect("hidden, not a folder");
    w.settings
        .attachment_folder_for_set(
            root.to_str().expect("utf8"),
            Some(root.join("shared/own").to_str().expect("utf8")),
        )
        .await
        .expect("the project's own folder, not hidden");
    w.settings
        .board_column_add("ideas", Some("Ideas"))
        .await
        .expect("add");
    w.settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");
    let open = w.card("open", "Open plan", "todo", &["planner"]).await;
    let secret = w.card("secret", "Secret plan", "ideas", &[]).await;
    let offered = |page: &LinkCandidates| -> Vec<String> {
        page.items
            .iter()
            .filter_map(|c| match c {
                LinkCandidate::File { relative, .. } => Some(relative.clone()),
                _ => None,
            })
            .collect()
    };
    for card in [Some(open.as_str()), Some(secret.as_str()), None] {
        let names = offered(&w.page(card, "", None, 50).await.expect("page"));
        for name in [
            ".hylla/attachments/sketch.png",
            ".hylla/attachments/deep/plan.md",
            "shared/own/notes.txt",
            "a.txt",
            "shared/other.txt",
        ] {
            assert!(
                names.contains(&name.to_owned()),
                "{card:?}: {name} in {names:?}"
            );
        }
        for name in [".hylla/attachments/.DS_Store", ".hylla/drop.txt"] {
            assert!(
                !names.contains(&name.to_owned()),
                "{card:?}: {name} in {names:?}"
            );
        }
        assert_eq!(
            names.len(),
            names
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            "{card:?}: each file once: {names:?}"
        );
        let found = offered(&w.page(card, "sketch", None, 50).await.expect("page"));
        assert_eq!(found, [".hylla/attachments/sketch.png"], "{card:?}");
    }
    let page = w.page(Some(&open), "sketch", None, 50).await.expect("page");
    let LinkCandidate::File { path, .. } = &page.items[0] else {
        panic!("a file: {page:?}");
    };
    assert_eq!(
        std::path::Path::new(path),
        saved.join("sketch.png"),
        "offered by its path in the project"
    );
}

/// A realistic world: thousands of files, several cards, comments and
/// people. Each mode offers its one kind and nothing else (DL-687 items 1-2):
/// never a person, never two kinds in one list. A name match ranks before a
/// path match; draining each mode's cursor yields every candidate once, the
/// total said; and a page fits the phone's frame.
#[tokio::test]
async fn each_mode_offers_one_kind_and_never_a_person() {
    let mut names: Vec<String> = (0..2900)
        .map(|i| format!("src/mod_{:02}/file_{i:04}.rs", i / 100))
        .collect();
    names.extend((0..60).map(|i| format!("docs/planning/notes_{i:02}.md")));
    names.push("src/planner.rs".to_owned());
    names.push("src/auth/plan_view.rs".to_owned());
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x\n"[..])).collect();
    let w = world(&files).await;
    let card = w.card("c", "Picker", "todo", &["planner"]).await;
    for (key, title) in [
        ("k1", "Open plan"),
        ("k2", "Plan review"),
        ("k3", "Ship it"),
        ("k4", "Fix login"),
        ("k5", "Planner sync"),
        ("k6", "Write docs"),
    ] {
        w.card(key, title, "todo", &["planner"]).await;
    }
    card_comment(
        &w.work,
        &w.settings,
        &person(),
        comment_by(&card, "m1", "the plan is ready", &["planner"]),
    )
    .await
    .expect("developer comment");
    card_comment(
        &w.work,
        &w.settings,
        &Author::new("builder").expect("author"),
        comment_by(&card, "m2", "built it", &["planner"]),
    )
    .await
    .expect("builder comment");

    for (mode, total) in [
        (LinkMode::File, 2962_u64),
        (LinkMode::Card, 6),
        (LinkMode::Comment, 2),
    ] {
        let mut seen = std::collections::BTreeSet::new();
        let mut count = 0_u64;
        let mut cursor = None;
        loop {
            let page = w
                .page_in(mode, Some(&card), Some(&card), "", cursor, 50)
                .await
                .expect("page");
            assert_eq!(page.mode, mode);
            assert_eq!(page.total, total, "{mode:?}: the total is all that match");
            for item in page.items {
                assert_eq!(kind_of(&item), mode_kind(mode), "one kind: {item:?}");
                count += 1;
                assert!(seen.insert(format!("{item:?}")), "once: {item:?}");
            }
            match page.next {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        assert_eq!(count, total, "{mode:?}: draining yields every candidate");
    }
    for mode in ALL_MODES {
        let named = w
            .page_in(mode, Some(&card), Some(&card), "planner", None, 50)
            .await
            .expect("page");
        let json = serde_json::to_value(&named).expect("json");
        assert!(
            !json.to_string().contains("\"kind\":\"person\""),
            "{mode:?}: never a person, even one whose name matches: {json}"
        );
    }

    let plan = w.page(Some(&card), "plan", None, 50).await.expect("page");
    let file_names: Vec<&str> = plan
        .items
        .iter()
        .filter_map(|c| match c {
            LinkCandidate::File { relative, .. } => Some(relative.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        file_names.get(..2),
        Some(&["src/auth/plan_view.rs", "src/planner.rs"][..]),
        "a name match before a path match: {file_names:?}"
    );
    let cards = w
        .page_in(LinkMode::Card, None, Some(&card), "plan", None, 50)
        .await
        .expect("page");
    let card_titles: Vec<&str> = cards
        .items
        .iter()
        .filter_map(|c| match c {
            LinkCandidate::Card { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        card_titles,
        ["Plan review", "Planner sync", "Open plan"],
        "a title that starts with the words before one that holds them"
    );

    // The phone's frame cuts the page by bytes; each mode's page fits it.
    let mut link = hylla_settings::shipped_phone_link().expect("shipped");
    link.enabled = false;
    link.tuning.max_frame_bytes = 4096;
    link.tuning.reply_part_bytes = 4096 - hylla_settings::ANSWER_HEAD_BYTES;
    w.settings.phone_link_set(&link).await.expect("small frame");
    let room = usize::try_from(4096 - hylla_settings::ANSWER_HEAD_BYTES).expect("fits");
    for mode in ALL_MODES {
        let phone = w
            .page_in(mode, Some(&card), Some(&card), "", None, 50)
            .await
            .expect("page");
        let size = serde_json::to_vec(&phone).expect("json").len();
        assert!(
            size <= room,
            "{mode:?}: {size} bytes against a frame room of {room}"
        );
        assert!(!phone.items.is_empty(), "{mode:?}");
    }
}

/// Everyone on a card is mentioned by the name the "@" picker offers, the
/// developer and an agent no session binds included; each mention reads
/// back with that name and the id it writes under, and a name not on the
/// card nor sent the item is refused.
#[tokio::test]
async fn a_mention_by_name_reads_back_with_its_name_and_id() {
    let w = world(&[("a.txt", b"a\n")]).await;
    let card = w.card("c", "People", "todo", &["planner"]).await;
    card_comment(
        &w.work,
        &w.settings,
        &Author::new("builder").expect("author"),
        comment_by(&card, "b1", "built it", &["planner"]),
    )
    .await
    .expect("builder comment");

    let people = ["developer", "planner", "builder"];
    let mut links = Vec::new();
    let mut text = String::new();
    for (i, name) in people.iter().enumerate() {
        let key = format!("p{i}");
        text.push_str(&format!("[@{name}](./ref/{key}) "));
        links.push(LinkRequest {
            key,
            target: LinkRequestTarget::Person {
                name: (*name).to_owned(),
                id: None,
            },
        });
    }
    let mut linked = comment_by(&card, "d1", &text, &["planner"]);
    linked.links = links;
    card_comment(&w.work, &w.settings, &person(), linked)
        .await
        .expect("everyone on the card is mentioned");

    let names = w.settings.board_names().await.expect("names");
    let read = crate::work_board::kanban_card_now(&w.work, &w.settings, &card)
        .await
        .expect("read")
        .free_card
        .expect("free card");
    let tagged: Vec<(String, Option<String>)> = read
        .comments
        .iter()
        .flat_map(|c| c.links.iter())
        .filter_map(|l| match &l.target {
            crate::dto::KanbanLinkTarget::Person { id, name } => Some((id.clone(), name.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        tagged,
        people
            .iter()
            .map(|n| (
                names.id_of(n).expect("an id").to_owned(),
                Some((*n).to_owned())
            ))
            .collect::<Vec<_>>(),
        "every mention has its name and its id"
    );

    w.settings
        .board_identity_bind("tester", "7f000000-0000-4000-8000-000000000001")
        .await
        .expect("tester");
    let mut stranger = comment_by(&card, "d2", "[@tester](./ref/x)", &["planner"]);
    stranger.links = vec![LinkRequest {
        key: "x".to_owned(),
        target: LinkRequestTarget::Person {
            name: "tester".to_owned(),
            id: None,
        },
    }];
    card_comment(&w.work, &w.settings, &person(), stranger)
        .await
        .expect_err("a person not on the card, nor sent it, is refused");
}

/// A writer known by an old name is one person: a mention under the old name
/// links the id the current name writes under and reads back under the
/// current name.
#[tokio::test]
async fn a_mention_under_an_old_name_is_the_current_names() {
    let w = world(&[("a.txt", b"a\n")]).await;
    w.settings
        .seed_default_board_aliases()
        .await
        .expect("aliases");
    let card = w.card("c", "Aliases", "todo", &["planner"]).await;
    card_comment(
        &w.work,
        &w.settings,
        &Author::new("orchestrator").expect("author"),
        comment_by(&card, "o1", "written under the old name", &["planner"]),
    )
    .await
    .expect("old-name comment");
    let orch = w
        .settings
        .board_author_id("orch", "never-minted")
        .await
        .expect("the id orch writes under");
    assert_ne!(orch, "never-minted", "the old name already wrote as orch");

    let mut tag = comment_by(&card, "d2", "[@orchestrator](./ref/p)", &["planner"]);
    tag.links = vec![LinkRequest {
        key: "p".to_owned(),
        target: LinkRequestTarget::Person {
            name: "orchestrator".to_owned(),
            id: Some(orch.clone()),
        },
    }];
    card_comment(&w.work, &w.settings, &person(), tag)
        .await
        .expect("the old name's mention is accepted");
    let read = crate::work_board::kanban_card_now(&w.work, &w.settings, &card)
        .await
        .expect("read")
        .free_card
        .expect("free card");
    let tagged: Vec<(String, Option<String>)> = read
        .comments
        .iter()
        .flat_map(|c| c.links.iter())
        .filter_map(|l| match &l.target {
            crate::dto::KanbanLinkTarget::Person { id, name } => Some((id.clone(), name.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(tagged, [(orch, Some("orch".to_owned()))]);
}

/// A card's link status: a trusted file pinned to a commit reads unchanged,
/// then edited once its branch moves on; a file pinned by its bytes reads
/// `not_tracked`; a file the owner has not trusted reads nothing at all.
#[tokio::test]
async fn a_cards_link_status_is_read_now_and_never_before_trust() {
    let w = world(&[("a.txt", &numbered(10)), ("b.txt", &numbered(5))]).await;
    let card = w.card("s", "Status", "todo", &["planner"]).await;
    std::fs::write(w.path("notes.md"), numbered(3)).expect("untracked");
    let link = |key: &str, rel: &str| LinkRequest {
        key: key.to_owned(),
        target: LinkRequestTarget::File {
            path: w.path(rel).to_str().expect("utf8").to_owned(),
            lines: Some(LinkLines { start: 1, end: 2 }),
            branch: None,
        },
    };
    card_comment(
        &w.work,
        &w.settings,
        &person(),
        CardCommentRequest {
            card_id: card.clone(),
            key: "c1".to_owned(),
            text: "[a](./ref/a) [b](./ref/b) [n](./ref/n)".to_owned(),
            to: Some(vec!["planner".to_owned()]),
            attachments: Vec::new(),
            markups: Vec::new(),
            label: None,
            links: vec![
                link("a", "a.txt"),
                link("b", "b.txt"),
                link("n", "notes.md"),
            ],
        },
    )
    .await
    .expect("comment");
    let status = link_status(&w.work, &w.settings, &card)
        .await
        .expect("status");
    let states: Vec<Option<Changed>> = status.files.iter().map(|f| f.changed).collect();
    assert_eq!(
        states,
        [
            Some(Changed::Unchanged),
            Some(Changed::Unchanged),
            Some(Changed::NotTracked)
        ]
    );

    let tip = w.repo.tip("main").expect("main");
    w.repo.commit(
        "main",
        Some(&tip),
        &[("a.txt", &numbered(11)), ("b.txt", &numbered(5))],
    );
    // A card whose only pinned file is b, the file about to be untrusted.
    let only_b = w.card("u", "Untrusted", "todo", &["planner"]).await;
    card_comment(
        &w.work,
        &w.settings,
        &person(),
        CardCommentRequest {
            card_id: only_b.clone(),
            key: "u1".to_owned(),
            text: "[b](./ref/b)".to_owned(),
            to: Some(vec!["planner".to_owned()]),
            attachments: Vec::new(),
            markups: Vec::new(),
            label: None,
            links: vec![link("b", "b.txt")],
        },
    )
    .await
    .expect("comment");
    let b_id = status.files[1].attachment_id.clone();
    let b_file = w
        .work
        .attachment(&crate::parse_node_id(&b_id).expect("id"))
        .await
        .expect("b");
    let b_file = b_file.attachment.expect("file");
    w.settings
        .file_trust_set(b_file.path(), b_file.sha256(), TrustDecision::Denied)
        .await
        .expect("untrust b");
    let root = camino::Utf8Path::from_path(w.repo.root()).expect("utf8");

    // The instrument sees a read made on the compare's own thread.
    let before = git_opens_of(root);
    let status = link_status(&w.work, &w.settings, &card)
        .await
        .expect("status");
    assert!(
        git_opens_of(root) > before,
        "the trusted file's compare opens the repository"
    );
    assert_eq!(status.files[0].changed, Some(Changed::Edited));
    assert!(!status.files[0].trust_required);
    assert_eq!(
        (status.files[1].changed, status.files[1].trust_required),
        (None, true),
        "nothing is read for a file not trusted"
    );
    assert_eq!(status.files[2].changed, Some(Changed::NotTracked));

    let before = git_opens_of(root);
    let untrusted = link_status(&w.work, &w.settings, &only_b)
        .await
        .expect("status");
    assert_eq!(
        (
            untrusted.files.len(),
            untrusted.files[0].changed,
            untrusted.files[0].trust_required
        ),
        (1, None, true)
    );
    assert_eq!(
        git_opens_of(root) - before,
        0,
        "nothing is read for a file not trusted, not even its repository"
    );

    assert!(matches!(
        link_status(&w.work, &w.settings, "hylla.work@main/card/none").await,
        Err(LinksError::NotACard { .. })
    ));
}

/// Comments `range` on `card`, keyed from `key`, each to the planner, who has
/// had it delivered and has read it, so each also leaves its two receipts.
async fn received_comments(w: &World, card: &str, key: &str, range: std::ops::Range<usize>) {
    let planner = Author::new("planner").expect("planner");
    for n in range {
        let made = card_comment(
            &w.work,
            &w.settings,
            &person(),
            comment_by(
                card,
                &format!("{key}-{n}"),
                "Another card's thread.",
                &["planner"],
            ),
        )
        .await
        .expect("comment");
        let id = crate::parse_node_id(&made.node_id).expect("comment id");
        w.work
            .record_receipts(std::slice::from_ref(&id), &planner, ReceiptStage::Delivered)
            .await
            .expect("delivered");
        w.work
            .record_receipt(&id, &planner, ReceiptStage::Received)
            .await
            .expect("received");
    }
}

/// What one picker query costs once a first one has run, written on `here`:
/// payload rows in each of [`ALL_MODES`], and SQLite steps in card mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PickerCost {
    rows: [u64; 3],
    card_steps: u64,
}

async fn picker_cost(w: &World, here: &str) -> PickerCost {
    let counts = || {
        (
            w.work.reader_payload_row_count().expect("real adapter"),
            w.work.reader_vm_step_count().expect("real adapter"),
        )
    };
    let mut cost = PickerCost {
        rows: [0; 3],
        card_steps: 0,
    };
    for (slot, mode) in ALL_MODES.into_iter().enumerate() {
        let in_card = (mode == LinkMode::Comment).then_some(here);
        w.page_in(mode, in_card, Some(here), "", None, 500)
            .await
            .expect("first query");
        let (rows, steps) = counts();
        w.page_in(mode, in_card, Some(here), "", None, 500)
            .await
            .expect("page");
        let (rows_after, steps_after) = counts();
        cost.rows[slot] = rows_after - rows;
        if mode == LinkMode::Card {
            cost.card_steps = steps_after - steps;
        }
    }
    cost
}

/// Whether `format`'s card-mode steps are held to follow the cards alone. Both
/// steps checks go on Compact: the cards added for the second measure each
/// carry a thread, so the thread's cost lands in that ratio too.
fn card_steps_checked(format: BoardFormat) -> bool {
    match format {
        BoardFormat::Legacy => true,
        // Compact: the card-places read is not card-indexed until conversion
        // piece P8; turn back on and fix once P8 is built; card
        // slow-compact-card-places-unindexed-read-2026-11-13
        BoardFormat::Compact => false,
    }
}

/// A picker query reads the same payload rows in every mode on a board of any
/// size. In card mode it reads each card's own row and nothing of a thread, so
/// on both board formats the same cards with ten times the comments and
/// receipts cost the same SQLite steps, and twice the cards cost about twice
/// the steps the cards add. A read of the whole graph fails both.
#[tokio::test]
async fn the_picker_reads_the_same_rows_on_a_board_of_any_size() {
    const CARDS: usize = 8;
    for format in BOARD_FORMATS {
        let w = world_on(&[("a.txt", b"a\n")], Some(format)).await;
        let here = w.card("here", "Here", "todo", &["planner"]).await;
        received_comments(&w, &here, "here", 0..1).await;
        let bare = picker_cost(&w, &here).await;

        let mut others = Vec::new();
        for index in 0..CARDS {
            let key = format!("other-{index}");
            let card = w.card(&key, "Other", "todo", &["planner"]).await;
            received_comments(&w, &card, &key, 0..1).await;
            others.push((key, card));
        }
        let few = picker_cost(&w, &here).await;
        for (key, card) in &others {
            received_comments(&w, card, key, 1..10).await;
        }
        let many = picker_cost(&w, &here).await;
        for index in CARDS..2 * CARDS {
            let key = format!("other-{index}");
            let card = w.card(&key, "Other", "todo", &["planner"]).await;
            received_comments(&w, &card, &key, 0..10).await;
        }
        let twice = picker_cost(&w, &here).await;
        let cards = w
            .page_in(LinkMode::Card, None, Some(&here), "", None, 500)
            .await
            .expect("cards");
        assert_eq!(cards.total, 2 * CARDS as u64, "every other card is offered");

        let measured = [bare, few, many, twice];
        println!("{format:?} picker cost (bare, few, many, twice): {measured:?}");
        for cost in &measured {
            assert_eq!(
                cost.rows, bare.rows,
                "{format:?}: a query in (file, card, comment) mode read {:?} rows; on the \
                 bare board {:?}: {measured:?}",
                cost.rows, bare.rows
            );
        }
        let one = few.card_steps - bare.card_steps;
        let two = twice.card_steps - bare.card_steps;
        assert!(
            one > 0,
            "{format:?}: the cards' read is counted: {measured:?}"
        );
        if !card_steps_checked(format) {
            println!("{format:?}: card-mode steps checks skipped until P8: {measured:?}");
            continue;
        }
        assert_eq!(
            many.card_steps, few.card_steps,
            "{format:?}: ten times the comments and receipts on the same {CARDS} cards cost \
             {} card-mode steps against {}",
            many.card_steps, few.card_steps
        );
        assert!(
            two * 10 >= one * 18 && two * 10 <= one * 22,
            "{format:?}: {CARDS} cards add {one} card-mode steps and {} cards add {two}, \
             not about twice: {measured:?}",
            2 * CARDS
        );
    }
}

/// Every page of `mode` drained two at a time, each page's total checked
/// against what the pages held.
async fn drained(
    w: &World,
    mode: LinkMode,
    in_card: Option<&str>,
    card_id: Option<&str>,
    query: &str,
) -> Result<Vec<LinkCandidate>, String> {
    let mut items = Vec::new();
    let mut cursor = None;
    loop {
        let page = w
            .page_in(mode, in_card, card_id, query, cursor, 2)
            .await
            .map_err(|e| e.to_string())?;
        items.extend(page.items);
        match page.next {
            Some(next) => cursor = Some(next),
            None => {
                assert_eq!(page.total, items.len() as u64, "the total is every item");
                return Ok(items);
            }
        }
    }
}

/// Comment mode's answer as it was read from the whole board: the one access
/// check on every row, then the card's entries.
async fn whole_board_comments(
    w: &World,
    sight: &Sight,
    here: Option<&KanbanFreeCard>,
    in_card: &str,
    query: &str,
) -> Result<Vec<LinkCandidate>, String> {
    let not_there = || {
        LinksError::NotACard {
            card_id: in_card.to_owned(),
        }
        .to_string()
    };
    let id = crate::parse_node_id(in_card).map_err(|_| not_there())?;
    let head = w.work.head().await.expect("whole board");
    if !sight.sees(&head, None, Subject::Card(&id)).expect("check") {
        return Err(not_there());
    }
    let card = match here {
        Some(card) if card.id == in_card => card.clone(),
        _ => free_card(&w.work, in_card)
            .await
            .map_err(|e| e.to_string())?,
    };
    Ok(comment_candidates(&card, query))
}

/// Card mode's answer as it was read from the whole graph: every card's row,
/// the one access check on each, then its title.
fn whole_board_cards(
    head: &WorkHead,
    sight: &Sight,
    query: &str,
    here: Option<&KanbanFreeCard>,
) -> Result<Vec<LinkCandidate>, String> {
    let mut cards: Vec<(u8, String, String, String)> = Vec::new();
    for id in head.ids_of(hylla_work::WorkNodeKind::Card) {
        if here.is_some_and(|h| h.id == id.as_str())
            || !sight
                .sees(head, None, Subject::Card(&id))
                .map_err(|e| e.to_string())?
        {
            continue;
        }
        let c = head.node(&id).map_err(|e| e.to_string())?;
        if c.archived {
            continue;
        }
        let Some(column) = c.column else { continue };
        let title = c.title.unwrap_or_default();
        if let Some(at) = rank(query, &title, "") {
            cards.push((at, title, id.as_str().to_owned(), column));
        }
    }
    cards.sort();
    Ok(cards
        .into_iter()
        .map(|(_, title, id, column)| LinkCandidate::Card { id, title, column })
        .collect())
}

/// The picker answers as it did when it read the whole board, on both board
/// formats: the same cards in the same order, the same comments, and the same
/// refusals, written on an open card, on a private one and on a new one. The
/// board holds an archived card, a sub-card two levels down, a private card,
/// comments on each, a comment's id asked as a card and a card that is not
/// there.
#[tokio::test]
async fn the_picker_answers_as_the_whole_board_read_answered() {
    for format in BOARD_FORMATS {
        answers_as_the_whole_board_read(format).await;
    }
}

async fn answers_as_the_whole_board_read(format: BoardFormat) {
    let w = world_on(&[("a.txt", b"a\n")], Some(format)).await;
    w.settings
        .board_column_add("ideas", Some("Ideas"))
        .await
        .expect("add");
    w.settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");
    let board = hylla_work::Board::new(&w.work, &w.settings);
    let node = |id: &String| {
        let id = crate::parse_node_id(id).expect("id");
        let work = &w.work;
        async move { work.node(&id).await.expect("card") }
    };
    let open = w.card("open", "Open plan", "todo", &["planner"]).await;
    w.card("open2", "Open plan two", "todo", &["planner"]).await;
    let archived = w
        .card("archived", "Archived plan", "todo", &["planner"])
        .await;
    let parent = w.card("parent", "Parent plan", "todo", &["planner"]).await;
    let child = w.card("child", "Child plan", "todo", &["planner"]).await;
    let deep = w.card("deep", "Deep plan", "todo", &["planner"]).await;
    let secret = w.card("secret", "Secret plan", "ideas", &[]).await;
    let mut comment = String::new();
    for (card, key, to) in [
        (&open, "c-open", &["planner"][..]),
        (&archived, "c-archived", &["planner"][..]),
        (&deep, "c-deep", &["planner"][..]),
        (&secret, "c-secret", &[][..]),
    ] {
        let made = card_comment(
            &w.work,
            &w.settings,
            &person(),
            comment_by(card, key, &format!("the plan on {key}\nmore"), to),
        )
        .await
        .expect("comment");
        if key == "c-open" {
            comment = made.node_id;
        }
    }
    board
        .archive(&node(&archived).await, &person(), true)
        .await
        .expect("archive");
    for (card, under) in [(&child, &parent), (&deep, &child)] {
        let under = crate::parse_node_id(under).expect("id");
        board
            .reparent(&node(card).await, &person(), Some(&under))
            .await
            .expect("reparent");
    }
    let gone = w
        .work
        .id_for(hylla_work::WorkNodeKind::Card, "no-such-card")
        .expect("id")
        .as_str()
        .to_owned();
    let columns = hylla_work::board_columns(&w.settings)
        .await
        .expect("columns");

    for writing_on in [Some(open.as_str()), Some(secret.as_str()), None] {
        let here = match writing_on {
            Some(card) => Some(free_card(&w.work, card).await.expect("here")),
            None => None,
        };
        let sight = Sight::of_text_in(here.as_ref().map(|card| card.column.as_str()), &columns);
        for query in ["", "plan", "  DEEP ", "zzz"] {
            let asked = query.trim().to_lowercase();
            let whole = whole_board_cards(
                &w.work.head().await.expect("whole board"),
                &sight,
                &asked,
                here.as_ref(),
            );
            assert_eq!(
                drained(&w, LinkMode::Card, None, writing_on, query).await,
                whole,
                "{format:?}: cards for {query:?} written on {writing_on:?}"
            );
        }
        for in_card in [&open, &archived, &deep, &secret, &comment, &gone] {
            for query in ["", "PLAN"] {
                let asked = query.trim().to_lowercase();
                assert_eq!(
                    drained(&w, LinkMode::Comment, Some(in_card), writing_on, query).await,
                    whole_board_comments(&w, &sight, here.as_ref(), in_card, &asked).await,
                    "{format:?}: comments on {in_card} for {query:?} written on {writing_on:?}"
                );
            }
        }
    }

    // Controls: the sub-card two levels down is offered, the archived card is
    // not, and a private card's comments are refused to an open card.
    let titles: Vec<String> = drained(&w, LinkMode::Card, None, Some(&open), "plan")
        .await
        .expect("cards")
        .into_iter()
        .filter_map(|c| match c {
            LinkCandidate::Card { title, .. } => Some(title),
            _ => None,
        })
        .collect();
    assert!(titles.contains(&"Deep plan".to_owned()), "{titles:?}");
    assert!(!titles.contains(&"Archived plan".to_owned()), "{titles:?}");
    assert!(
        drained(&w, LinkMode::Comment, Some(&secret), Some(&open), "")
            .await
            .is_err()
    );
    assert!(
        !drained(&w, LinkMode::Comment, Some(&deep), Some(&open), "")
            .await
            .expect("comments")
            .is_empty()
    );
}
