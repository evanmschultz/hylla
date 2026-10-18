//! The `[[` picker's pages and a card's link status, over a real git
//! repository, real files, the real storage adapter and settings store.

use std::path::PathBuf;

use hylla_ingest::testing::git_opens_of;
use hylla_ingest::testing::git_repo::GitRepo;
use hylla_settings::{SettingsDb, TrustDecision};
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{Author, WorkGraph};

use super::*;
use crate::card_write::{card_comment, card_create};
use crate::dto::{
    CardCommentRequest, CardCreateRequest, LinkLines, LinkRequest, LinkRequestTarget,
};

const PLANNER: &str = "0b7a4e9e-3a52-4c5e-9d0e-6f1a2b3c4d5e";

struct World {
    _dir: tempfile::TempDir,
    repo: GitRepo,
    work: WorkGraph,
    settings: SettingsDb,
}

async fn world(files: &[(&str, &[u8])]) -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = std::fs::canonicalize(dir.path())
        .expect("canonical")
        .join("project");
    std::fs::create_dir(&root).expect("project");
    let repo = GitRepo::init(&root);
    repo.commit("main", None, files);
    repo.checkout("main", files);
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    // As every surface that writes opens it: each writer stored by id.
    let work = WorkGraph::from_storage(std::sync::Arc::new(storage))
        .await
        .expect("schema")
        .with_author_ids(settings.clone());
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
        LinkCandidate::Person { .. } => "person",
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

    async fn page(
        &self,
        card_id: Option<&str>,
        query: &str,
        cursor: Option<u64>,
        limit: u32,
    ) -> Result<LinkCandidates, LinksError> {
        link_candidates(
            &self.work,
            &self.settings,
            LinkCandidatesRequest {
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
/// card, a new one included; the entries on the card being
/// written on are offered, and so is everyone on it, by id, with why, and
/// a name with no id says so.
#[tokio::test]
async fn the_picker_offers_cards_entries_and_people_by_the_rules() {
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

    let cards = |page: &LinkCandidates| -> Vec<String> {
        page.items
            .iter()
            .filter_map(|c| match c {
                LinkCandidate::Card { title, .. } => Some(title.clone()),
                _ => None,
            })
            .collect()
    };
    let on_open = w.page(Some(&open), "plan", None, 50).await.expect("page");
    // Never the card being written on: a link to itself goes nowhere.
    assert_eq!(cards(&on_open), ["Open plan two"], "no private title");
    let on_secret = w.page(Some(&secret), "plan", None, 50).await.expect("page");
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

    assert!(on_open.items.iter().any(|c| matches!(c,
        LinkCandidate::Comment { entry, first_line, author, .. }
            if entry == "comment" && first_line == "the plan is ready" && author == "developer")));

    let people = w.page(Some(&open), "", None, 50).await.expect("page");
    let mut found: Vec<(String, Option<String>, Vec<String>)> = people
        .items
        .into_iter()
        .filter_map(|c| match c {
            LinkCandidate::Person { name, id, why } => Some((name, id, why)),
            _ => None,
        })
        .collect();
    found.sort();
    let developer = w
        .settings
        .board_author_id("developer", "never-minted")
        .await
        .expect("the id the developer wrote under");
    assert_ne!(developer, "never-minted", "the developer already wrote");
    assert_eq!(
        found,
        vec![
            (
                "developer".to_owned(),
                Some(developer),
                vec!["made the card".to_owned(), "wrote here".to_owned()]
            ),
            (
                "planner".to_owned(),
                Some(PLANNER.to_owned()),
                vec!["sent to".to_owned()]
            ),
        ],
        "a writer no session binds is offered by the id they wrote under"
    );
}

/// A realistic world: thousands of files, several cards, comments and
/// people. The first page holds some of every group, people and the
/// card's own entries first; a name match ranks before a path match; and
/// draining the cursor still yields every candidate once, the total said.
#[tokio::test]
async fn every_group_is_on_the_first_page_of_a_real_sized_world() {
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

    let first = w.page(Some(&card), "", None, 50).await.expect("page");
    let kinds: std::collections::BTreeSet<&str> = first.items.iter().map(kind_of).collect();
    assert_eq!(
        kinds,
        ["card", "comment", "file", "person"].into_iter().collect(),
        "every group on page one: {:?}",
        first.items.iter().map(kind_of).collect::<Vec<_>>()
    );
    let people = first
        .items
        .iter()
        .filter(|c| kind_of(c) == "person")
        .count();
    assert_eq!(people, 3, "everyone on the card fits page one");
    assert_eq!(
        first.counts,
        LinkCounts {
            people: 3,
            comments: 2,
            cards: 6,
            files: 2962
        },
        "each group says how many match"
    );
    assert_eq!(first.total, 2962 + 6 + 2 + 3, "the total is all that match");

    let mut seen = std::collections::BTreeSet::new();
    let mut count = 0_u64;
    let mut cursor = None;
    loop {
        let page = w.page(Some(&card), "", cursor, 50).await.expect("page");
        assert_eq!(page.total, first.total);
        for item in page.items {
            count += 1;
            assert!(seen.insert(format!("{item:?}")), "once: {item:?}");
        }
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(count, first.total, "draining yields every candidate");

    let plan = w.page(Some(&card), "plan", None, 50).await.expect("page");
    assert!(
        plan.items
            .iter()
            .any(|c| matches!(c, LinkCandidate::Person { name, .. } if name == "planner")),
        "a person whose name matches is on page one, however many paths match"
    );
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
    let card_titles: Vec<&str> = plan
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

    // The phone's frame cuts the page by bytes; the first page still holds
    // every group, and fits the frame.
    let mut link = hylla_settings::shipped_phone_link().expect("shipped");
    link.enabled = false;
    link.tuning.max_frame_bytes = 4096;
    link.tuning.reply_part_bytes = 4096 - hylla_settings::ANSWER_HEAD_BYTES;
    w.settings.phone_link_set(&link).await.expect("small frame");
    let room = usize::try_from(4096 - hylla_settings::ANSWER_HEAD_BYTES).expect("fits");
    let phone = w.page(Some(&card), "", None, 50).await.expect("page");
    let size = serde_json::to_vec(&phone).expect("json").len();
    assert!(size <= room, "{size} bytes against a frame room of {room}");
    let kinds: std::collections::BTreeSet<&str> = phone.items.iter().map(kind_of).collect();
    assert_eq!(
        kinds,
        ["card", "comment", "file", "person"].into_iter().collect(),
        "every group on the phone's page one: {:?}",
        phone.items.iter().map(kind_of).collect::<Vec<_>>()
    );
}

/// Everyone who wrote on a card is offered by the id the write checks a
/// person link against, the developer and an agent no session binds
/// included; the link each offer makes is accepted end to end, and a person
/// not on the card is refused.
#[tokio::test]
async fn a_picked_person_is_the_one_the_write_accepts() {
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

    let page = w.page(Some(&card), "", None, 50).await.expect("page");
    let people: Vec<(String, Option<String>)> = page
        .items
        .into_iter()
        .filter_map(|c| match c {
            LinkCandidate::Person { name, id, .. } => Some((name, id)),
            _ => None,
        })
        .collect();
    assert_eq!(
        people.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["developer", "planner", "builder"]
    );
    let mut links = Vec::new();
    let mut text = String::new();
    for (i, (name, id)) in people.iter().enumerate() {
        let id = id.clone().unwrap_or_else(|| panic!("{name} has no id"));
        let key = format!("p{i}");
        text.push_str(&format!("[@{name}](./ref/{key}) "));
        links.push(LinkRequest {
            key,
            target: LinkRequestTarget::Person { id },
        });
    }
    let mut linked = comment_by(&card, "d1", &text, &["planner"]);
    linked.links = links;
    card_comment(&w.work, &w.settings, &person(), linked)
        .await
        .expect("every offered person is accepted");

    // Each tag reads back by the name it was picked under, a writer no
    // session binds included.
    let read = crate::work_board::kanban_card_now(&w.work, &w.settings, &card)
        .await
        .expect("read")
        .free_card
        .expect("free card");
    let tagged: Vec<Option<String>> = read
        .comments
        .iter()
        .flat_map(|c| c.links.iter())
        .filter_map(|l| match &l.target {
            crate::dto::KanbanLinkTarget::Person { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        tagged,
        people
            .iter()
            .map(|(n, _)| Some(n.clone()))
            .collect::<Vec<_>>(),
        "every tag is named"
    );

    let mut stranger = comment_by(&card, "d2", "[@x](./ref/x)", &["planner"]);
    stranger.links = vec![LinkRequest {
        key: "x".to_owned(),
        target: LinkRequestTarget::Person {
            id: "7f000000-0000-4000-8000-000000000001".to_owned(),
        },
    }];
    card_comment(&w.work, &w.settings, &person(), stranger)
        .await
        .expect_err("a person not on the card is refused");
}

/// A writer known by an old name and its current one is one person: one row,
/// under the current name, with the one id it writes under; an old name finds
/// that row as a search word, never as a row of its own; and the tag it makes
/// reads back under the same name the row showed.
#[tokio::test]
async fn a_writer_with_an_alias_is_one_person_under_the_current_name() {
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

    let people = |page: LinkCandidates| -> Vec<(String, Option<String>, Vec<String>)> {
        page.items
            .into_iter()
            .filter_map(|c| match c {
                LinkCandidate::Person { name, id, why } => Some((name, id, why)),
                _ => None,
            })
            .collect()
    };
    // Only the old name is on the card so far: it is offered under the
    // current one, by the id it wrote under.
    let only_old = people(w.page(Some(&card), "orch", None, 50).await.expect("page"));
    assert_eq!(
        only_old,
        vec![(
            "orch".to_owned(),
            Some(orch.clone()),
            vec!["wrote here".to_owned()]
        )],
        "the old name's row is the current name's"
    );

    card_comment(
        &w.work,
        &w.settings,
        &person(),
        comment_by(&card, "d1", "for the current name", &["orch"]),
    )
    .await
    .expect("sent to the current name");
    let all = people(w.page(Some(&card), "", None, 50).await.expect("page"));
    let orch_rows: Vec<_> = all
        .iter()
        .filter(|(name, _, _)| ["orch", "orchestrator", "hylla-main"].contains(&name.as_str()))
        .cloned()
        .collect();
    assert_eq!(
        orch_rows,
        vec![(
            "orch".to_owned(),
            Some(orch.clone()),
            vec!["wrote here".to_owned(), "sent to".to_owned()]
        )],
        "one row, the current name, its id: {all:?}"
    );
    for old in ["orchestrator", "hylla-main", "orch"] {
        let found = people(w.page(Some(&card), old, None, 50).await.expect("page"));
        assert_eq!(
            found.iter().map(|(n, _, _)| n.as_str()).collect::<Vec<_>>(),
            ["orch"],
            "{old:?} finds the one row"
        );
    }

    let mut tag = comment_by(&card, "d2", "[@orch](./ref/p)", &["planner"]);
    tag.links = vec![LinkRequest {
        key: "p".to_owned(),
        target: LinkRequestTarget::Person { id: orch.clone() },
    }];
    card_comment(&w.work, &w.settings, &person(), tag)
        .await
        .expect("the offered id is accepted");
    let read = crate::work_board::kanban_card_now(&w.work, &w.settings, &card)
        .await
        .expect("read")
        .free_card
        .expect("free card");
    let tagged: Vec<Option<String>> = read
        .comments
        .iter()
        .flat_map(|c| c.links.iter())
        .filter_map(|l| match &l.target {
            crate::dto::KanbanLinkTarget::Person { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        tagged,
        [Some("orch".to_owned())],
        "the Links row says the name the text says"
    );

    // On a card no name of theirs wrote on, only sent to, a writer no
    // session binds is still offered by the id they write under.
    w.settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["planner".to_owned(), "orch".to_owned()],
        })
        .await
        .expect("orch is a declared recipient");
    let sent = w.card("s", "Only sent", "todo", &["orch"]).await;
    let found = people(w.page(Some(&sent), "orch", None, 50).await.expect("page"));
    assert_eq!(
        found,
        vec![(
            "orch".to_owned(),
            Some(orch.clone()),
            vec!["sent to".to_owned()]
        )],
        "the id orch writes under, though orch never wrote here"
    );
    let mut tag = comment_by(&sent, "d3", "[@orch](./ref/p)", &["orch"]);
    tag.links = vec![LinkRequest {
        key: "p".to_owned(),
        target: LinkRequestTarget::Person { id: orch },
    }];
    card_comment(&w.work, &w.settings, &person(), tag)
        .await
        .expect("the offered id is accepted here too");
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
