//! The one access check every link passes (DL-691 item 3), on the real
//! stores: a real `work.db` and a real `settings.db`.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use hylla_work::{
    Author, NewCard, NewWorkNode, Place, Reader, Sight, Subject, WorkEdgeKind, WorkGraph, WorkNode,
    WorkNodeKind, board_columns,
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
/// all. A card no longer on the board holds nothing private.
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
    assert!(sees(&agent, Subject::ProjectFile));
    assert!(
        sees(&agent, Subject::Card(&gone)),
        "nothing private is held"
    );
    assert!(!agent.sees_place(Place::Card {
        column: Some("ideas")
    }));
    assert!(agent.sees_place(Place::Card { column: None }));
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
