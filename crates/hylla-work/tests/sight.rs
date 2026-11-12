//! The one access check every link passes (DL-691 item 3), on the real
//! stores: a real `work.db` and a real `settings.db`.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use hylla_work::settings_request::DecisionsAhead;
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, DraftTarget, DraftText, NewCard, NewWorkNode, Place,
    Reader, Sight, Subject, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
    board_columns,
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

async fn stores() -> Stores {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let work = WorkGraph::open_at(&root.join("work.db"), &cascade())
        .await
        .expect("work.db");
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    settings
        .board_column_add("ideas", Some("Ideas"))
        .await
        .expect("add");
    settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");
    Stores {
        _dir: dir,
        work,
        settings,
    }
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

async fn entry(
    s: &Stores,
    key: &str,
    kind: WorkNodeKind,
    edge: WorkEdgeKind,
    on: &NodeId,
) -> WorkNode {
    s.work
        .create(
            NewWorkNode {
                kind,
                key: key.to_owned(),
                author: agent(),
                body: format!("{key} says"),
                to: Vec::new(),
            },
            &[(edge, on.clone())],
        )
        .await
        .expect("entry")
}

/// The person sees everything; an agent sees every card outside the
/// person's private columns, and what is on one: its comments, and an answer
/// through the question it answers. People and project files are seen by
/// all. A card no longer on the board is no agent's: nothing says it was not
/// private.
#[tokio::test]
async fn the_check_sees_by_reader_and_by_where_the_target_lives() {
    let s = stores().await;
    let open = card(&s, "open", "backlog").await;
    let secret = card(&s, "secret", "ideas").await;
    let said = entry(&s, "c", WorkNodeKind::Comment, WorkEdgeKind::On, &secret.id).await;
    let asked = entry(
        &s,
        "q",
        WorkNodeKind::Question,
        WorkEdgeKind::On,
        &secret.id,
    )
    .await;
    let answered = entry(
        &s,
        "a",
        WorkNodeKind::Answer,
        WorkEdgeKind::Answers,
        &asked.id,
    )
    .await;
    let open_said = entry(&s, "oc", WorkNodeKind::Comment, WorkEdgeKind::On, &open.id).await;
    let columns = board_columns(&s.settings).await.expect("columns");
    let head = s.work.head().await.expect("head");
    let gone = s.work.id_for(WorkNodeKind::Card, "gone").expect("an id");

    let person = Sight::of(Reader::Person, &columns);
    let agent = Sight::of(Reader::Agent, &columns);
    let sees = |sight: &Sight, subject| sight.sees(&head, None, subject).expect("check");
    for subject in [
        Subject::Card(&open.id),
        Subject::Card(&secret.id),
        Subject::Entry(&said.id),
        Subject::Entry(&answered.id),
        Subject::Person,
        Subject::ProjectFile,
    ] {
        assert!(sees(&person, subject), "the person sees {subject:?}");
    }
    assert!(sees(&agent, Subject::Card(&open.id)));
    assert!(sees(&agent, Subject::Entry(&open_said.id)));
    assert!(!sees(&agent, Subject::Card(&secret.id)), "a private card");
    assert!(!sees(&agent, Subject::Entry(&said.id)), "a comment on it");
    assert!(!sees(&agent, Subject::Entry(&asked.id)), "a question on it");
    assert!(
        !sees(&agent, Subject::Entry(&answered.id)),
        "an answer, through its question"
    );
    assert!(sees(&agent, Subject::Person));
    // A file in an attachments folder, hidden or not, is a project file too.
    assert!(sees(&agent, Subject::ProjectFile));
    assert!(agent.sees_place(Place::ProjectFile));
    assert!(
        !sees(&agent, Subject::Card(&gone)),
        "nothing says a card not there was not private"
    );
    assert!(
        sees(&person, Subject::Card(&gone)),
        "the person sees every place"
    );
    assert!(!agent.sees_place(Place::Card {
        column: Some("ideas")
    }));
    assert!(agent.sees_place(Place::Card { column: None }));
}

/// A card no longer on the board is seen only through a column declared now and not
/// private: a name since removed may have been private, and nothing says it was not.
#[tokio::test]
async fn a_gone_card_is_seen_only_through_a_column_declared_now() {
    let s = stores().await;
    let columns = board_columns(&s.settings).await.expect("columns");
    let public = columns
        .list()
        .iter()
        .find(|column| !column.private)
        .expect("a public column")
        .name
        .clone();
    let private = columns
        .list()
        .iter()
        .find(|column| column.private)
        .expect("a private column")
        .name
        .clone();
    let agent = Sight::of(Reader::Agent, &columns);
    let gone = |column| Place::GoneCard { column };
    assert!(agent.sees_place(gone(Some(public.as_str()))), "the control");
    assert!(!agent.sees_place(gone(Some(private.as_str()))));
    assert!(!agent.sees_place(gone(Some("removed-since"))));
    assert!(!agent.sees_place(gone(None)));
    assert!(
        agent.sees_place(Place::Card {
            column: Some("removed-since")
        }),
        "a card on the board goes by its column as before"
    );
    let person = Sight::of(Reader::Person, &columns);
    assert!(person.sees_place(gone(Some("removed-since"))));
    let no_list = Sight::new(Reader::Agent, std::collections::BTreeSet::new());
    assert!(no_list.sees_place(gone(Some("removed-since"))));
}

/// A file attached to a card, or to a comment on it, lives where that card
/// lives: an agent sees it only when it sees the card.
#[tokio::test]
async fn a_file_is_seen_only_by_who_sees_its_card() {
    let s = stores().await;
    let open = card(&s, "open", "backlog").await;
    let secret = card(&s, "secret", "ideas").await;
    let said = entry(&s, "c", WorkNodeKind::Comment, WorkEdgeKind::On, &secret.id).await;
    // Apart from the stores: nothing in Hylla's own data folder is attached.
    let elsewhere = tempfile::tempdir().expect("tempdir");
    let file = elsewhere.path().join("notes.md");
    std::fs::write(&file, b"line 1\n").expect("a file");
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
    let attach = |on: NodeId| {
        let probed = AttachmentFile::probe(&file, None, &policy).expect("probe");
        let work = &s.work;
        async move {
            work.attach(&on, agent(), probed)
                .await
                .expect("attached")
                .id
        }
    };
    let on_open = attach(open.id.clone()).await;
    let on_secret = attach(secret.id.clone()).await;
    let on_comment = attach(said.id.clone()).await;
    let columns = board_columns(&s.settings).await.expect("columns");
    let head = s.work.head().await.expect("head");
    let agent_sight = Sight::of(Reader::Agent, &columns);
    let person = Sight::of(Reader::Person, &columns);
    let sees = |sight: &Sight, id| {
        sight
            .sees(&head, None, Subject::Attachment(id))
            .expect("check")
    };

    assert!(sees(&agent_sight, &on_open), "a file on an open card");
    assert!(!sees(&agent_sight, &on_secret), "a file on a private card");
    assert!(
        !sees(&agent_sight, &on_comment),
        "a file on a comment on a private card"
    );
    for id in [&on_open, &on_secret, &on_comment] {
        assert!(sees(&person, id), "the person sees {id:?}");
    }
}

/// A draft is the person's alone wherever it was written for, so on a card an agent
/// sees, the person reads the stored draft and the agent does not.
#[tokio::test]
async fn a_stored_draft_is_seen_by_the_person_and_by_no_agent() {
    let s = stores().await;
    let open = card(&s, "open", "backlog").await;
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    s.work
        .draft_save(
            &DraftTarget::Comment {
                card: open.id.clone(),
            },
            DraftText {
                text: "a draft".to_owned(),
                ..Default::default()
            },
            None,
            &limits,
        )
        .await
        .expect("saved");
    let head = s.work.head().await.expect("head");
    let drafts = head.ids_of(WorkNodeKind::Draft);
    let [draft] = drafts.as_slice() else {
        panic!("one draft: {drafts:?}");
    };
    let columns = board_columns(&s.settings).await.expect("columns");
    let ahead = DecisionsAhead::default();
    let at = s.work.high_water().await.expect("pin");
    let person = Sight::of(Reader::Person, &columns);
    let agent = Sight::of(Reader::Agent, &columns);

    assert!(
        person
            .sees_stored(&s.work, &ahead, draft, at)
            .await
            .expect("check"),
        "the person reads their own draft"
    );
    assert!(
        !agent
            .sees_stored(&s.work, &ahead, draft, at)
            .await
            .expect("check"),
        "a draft is no agent's"
    );
    assert!(
        agent
            .sees_stored(&s.work, &ahead, &open.id, at)
            .await
            .expect("check"),
        "the agent sees the card the draft is for"
    );
}

/// The narrow view a write checks its links on answers every subject as the whole
/// board answers it, for every reader. Card speed-3-card-scoped-reads-2026-11-12.
#[tokio::test]
async fn the_narrow_view_answers_as_the_whole_board_for_every_subject_and_reader() {
    let s = stores().await;
    let open = card(&s, "open", "backlog").await;
    let secret = card(&s, "secret", "ideas").await;
    let doomed = card(&s, "doomed", "backlog").await;
    let reparent = |child: WorkNode, parent: NodeId| {
        let work = &s.work;
        async move {
            work.reparent_card(
                &child,
                Some(&parent),
                hylla_work::ChangeLine {
                    author: agent(),
                    body: "nested".to_owned(),
                    change: hylla_work::BoardChange::Pinned,
                    to: Vec::new(),
                },
            )
            .await
            .expect("nested")
        }
    };
    let child = reparent(card(&s, "child", "backlog").await, secret.id.clone()).await;
    let grandchild = reparent(card(&s, "grandchild", "ready").await, child.id.clone()).await;
    let mut entries = Vec::new();
    for (on, side) in [(&secret.id, "secret"), (&open.id, "open")] {
        let said = entry(
            &s,
            &format!("c-{side}"),
            WorkNodeKind::Comment,
            WorkEdgeKind::On,
            on,
        )
        .await;
        let asked = entry(
            &s,
            &format!("q-{side}"),
            WorkNodeKind::Question,
            WorkEdgeKind::On,
            on,
        )
        .await;
        let answered = entry(
            &s,
            &format!("a-{side}"),
            WorkNodeKind::Answer,
            WorkEdgeKind::Answers,
            &asked.id,
        )
        .await;
        let outcome = entry(
            &s,
            &format!("o-{side}"),
            WorkNodeKind::Outcome,
            WorkEdgeKind::On,
            on,
        )
        .await;
        entries.extend([said.id, asked.id, answered.id, outcome.id]);
    }
    let elsewhere = tempfile::tempdir().expect("tempdir");
    let file = elsewhere.path().join("notes.md");
    std::fs::write(&file, b"line 1\n").expect("a file");
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
    let attach = |on: NodeId| {
        let probed = AttachmentFile::probe(&file, None, &policy).expect("probe");
        let work = &s.work;
        async move {
            work.attach(&on, agent(), probed)
                .await
                .expect("attached")
                .id
        }
    };
    let mut files = Vec::new();
    for on in [&open.id, &secret.id, &child.id, &grandchild.id, &doomed.id]
        .into_iter()
        .chain(&entries)
    {
        files.push(attach(on.clone()).await);
    }
    let on_secret = files[1].clone();
    s.work.delete_card(&doomed).await.expect("deleted");
    let gone = s.work.id_for(WorkNodeKind::Card, "never-made").expect("id");

    let columns = board_columns(&s.settings).await.expect("columns");
    let readers = [
        Sight::of(Reader::Person, &columns),
        Sight::person(),
        Sight::of(Reader::Agent, &columns),
        Sight::new(
            Reader::Agent,
            std::collections::BTreeSet::from(["ideas".to_owned()]),
        ),
        Sight::new(Reader::Agent, std::collections::BTreeSet::new()),
    ];
    let mut ids = vec![
        open.id.clone(),
        secret.id.clone(),
        doomed.id.clone(),
        child.id.clone(),
        grandchild.id.clone(),
        gone,
    ];
    ids.extend(entries);
    ids.extend(files);
    let at = s.work.high_water().await.expect("pin");
    let whole = s.work.head_at(at).await.expect("whole board");
    let subjects: Vec<Subject<'_>> = ids
        .iter()
        .flat_map(|id| {
            [
                Subject::Card(id),
                Subject::Entry(id),
                Subject::Attachment(id),
            ]
        })
        .chain([Subject::Person, Subject::ProjectFile])
        .collect();
    let all = s.work.sight_head_at(&subjects, at).await.expect("narrow");
    let mut pairs = 0;
    let mut hidden = 0;
    for subject in &subjects {
        // A view read for this subject alone, and one read for every subject.
        let alone = s
            .work
            .sight_head_at(std::slice::from_ref(subject), at)
            .await
            .expect("narrow");
        for sight in &readers {
            let there = sight.sees(&whole, None, *subject);
            for (view, what) in [(&alone, "alone"), (&all, "with all")] {
                let here = sight.sees_in(view, None, *subject);
                assert_eq!(
                    format!("{here:?}"),
                    format!("{there:?}"),
                    "{:?} on {subject:?}, read {what}: narrow against whole",
                    sight.reader()
                );
                pairs += 1;
            }
            hidden += usize::from(matches!(there, Ok(false)));
        }
    }
    assert_eq!(pairs, subjects.len() * readers.len() * 2);
    // An id is judged as what it names, so each counts once per variant asking it.
    // The two agent sights that know "ideas" is private each hide thirteen ids: the
    // private card, its comment, question, answer and outcome, the file on each of
    // those five, and the deleted card, the card never made and the file on the
    // deleted card, which no row places. The agent knowing no private column hides
    // those last three. Nested cards in open columns are seen.
    assert_eq!(hidden, 3 * (2 * 13 + 3), "the oracle's hidden subjects");
    let on_secret = Subject::Attachment(&on_secret);
    let alone = s
        .work
        .sight_head_at(&[on_secret], at)
        .await
        .expect("narrow");
    assert!(
        !readers[2]
            .sees_in(&alone, None, on_secret)
            .expect("read for"),
        "a file on a private card"
    );

    // A subject the view was not read for is refused, never seen.
    let agent_sight = &readers[2];
    let lone = s
        .work
        .sight_head_at(&[Subject::Card(&open.id)], at)
        .await
        .expect("narrow");
    for subject in [
        Subject::Card(&secret.id),
        Subject::Entry(&ids[6]),
        Subject::Attachment(&ids[ids.len() - 1]),
    ] {
        assert!(
            matches!(
                agent_sight.sees_in(&lone, None, subject),
                Err(WorkError::NotInSightView { .. })
            ),
            "{subject:?}"
        );
    }
    assert!(
        agent_sight
            .sees_in(&lone, None, Subject::Card(&open.id))
            .expect("read for")
    );
    assert!(
        agent_sight
            .sees_in(&lone, None, Subject::Entry(&open.id))
            .expect("read for that id"),
        "a card's id asked as an entry is still the card"
    );
    assert!(
        agent_sight
            .sees_in(&lone, None, Subject::Person)
            .expect("no row needed")
    );
}

/// Text written on a private card is the person's alone, so a link in it may
/// show anything; text on any other card is read by agents too, so a link in
/// it shows only what an agent sees.
#[tokio::test]
async fn text_on_a_card_is_read_by_the_least_seeing_reader_of_that_card() {
    let s = stores().await;
    let columns = board_columns(&s.settings).await.expect("columns");
    assert_eq!(
        Sight::of_text_in(Some("ideas"), &columns).reader(),
        Reader::Person
    );
    assert_eq!(
        Sight::of_text_in(Some("backlog"), &columns).reader(),
        Reader::Agent
    );
    assert_eq!(Sight::of_text_in(None, &columns).reader(), Reader::Agent);
}

/// The attachments folders declared for a project, hidden or not: the
/// declared default and the project's own folder, each relative to the
/// project's root, named by path as written or through a link to the
/// project. A folder outside the project holds none of its files, so it is
/// left out.
#[tokio::test]
async fn declared_attachment_folders_are_the_ones_inside_the_project() {
    use std::path::PathBuf;

    use hylla_work::new_file::declared_attachment_folders;

    let s = stores().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let real = std::fs::canonicalize(dir.path()).expect("real");
    let root = real.join("project");
    std::fs::create_dir_all(root.join(".hylla/attachments")).expect("default folder");
    std::fs::create_dir_all(root.join("shared/own")).expect("own folder");
    let linked = real.join("linked");
    std::os::unix::fs::symlink(&root, &linked).expect("a link to the project");
    let project = root.to_str().expect("utf8");

    let none = declared_attachment_folders(&s.settings, project)
        .await
        .expect("none declared");
    assert!(none.inside().is_empty());

    s.settings
        .seed_default_attachment_folder()
        .await
        .expect("the shipped default");
    s.settings
        .attachment_folder_for_set(
            project,
            Some(linked.join("shared/own").to_str().expect("utf8")),
        )
        .await
        .expect("own, named through the link");
    let folders = declared_attachment_folders(&s.settings, project)
        .await
        .expect("declared");
    assert_eq!(
        folders.inside(),
        [
            PathBuf::from(".hylla/attachments"),
            PathBuf::from("shared/own")
        ]
    );

    s.settings
        .attachment_folder_for_set(project, Some(real.join("outside").to_str().expect("utf8")))
        .await
        .expect("own, outside the project");
    let outside = declared_attachment_folders(&s.settings, project)
        .await
        .expect("declared");
    assert_eq!(
        outside.inside(),
        [PathBuf::from(".hylla/attachments")],
        "outside the project"
    );
}
