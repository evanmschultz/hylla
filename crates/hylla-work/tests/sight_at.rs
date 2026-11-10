//! The one access check read at a pin (DL-691 item 3): it answers exactly as
//! the check over a whole head does, for every reader and target, and reads
//! no row of a card it is not asked about. Real `work.db` and `settings.db`.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, NewCard, NewWorkNode, Reader, Sight, Subject,
    WorkEdgeKind, WorkGraph, WorkNode, WorkNodeKind, board_columns,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

struct Stores {
    _dir: tempfile::TempDir,
    files: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
}

/// A board whose "ideas" column is the person's alone.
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
        // Apart from the stores: nothing in Hylla's own data folder is attached.
        files: tempfile::tempdir().expect("files folder"),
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
                body: format!("{key} says ").repeat(16),
                to: Vec::new(),
            },
            &[(edge, on.clone())],
        )
        .await
        .expect("entry")
}

async fn attach(s: &Stores, on: &NodeId) -> NodeId {
    let file = s.files.path().join("notes.md");
    std::fs::write(&file, b"line 1\n").expect("a file");
    let policy = AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
    let probed = AttachmentFile::probe(&file, None, &policy).expect("probe");
    s.work
        .attach(on, agent(), probed)
        .await
        .expect("attached")
        .id
}

/// Every reader and target, the pinned check and the whole-head check give
/// the same answer: cards open and private, comments, a question, an answer
/// through its question, files on a card and on a comment, a card no longer
/// on the board, a person and a project file.
#[tokio::test]
async fn the_pinned_check_answers_as_the_whole_head_check() {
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
    let on_open = attach(&s, &open.id).await;
    let on_secret = attach(&s, &secret.id).await;
    let on_comment = attach(&s, &said.id).await;
    let gone = s.work.id_for(WorkNodeKind::Card, "gone").expect("an id");
    let columns = board_columns(&s.settings).await.expect("columns");
    let at = s.work.high_water().await.expect("pin");
    let head = s.work.head_at(at).await.expect("head");

    let subjects = [
        Subject::Card(&open.id),
        Subject::Card(&secret.id),
        Subject::Card(&gone),
        Subject::Entry(&said.id),
        Subject::Entry(&asked.id),
        Subject::Entry(&answered.id),
        Subject::Entry(&open_said.id),
        Subject::Attachment(&on_open),
        Subject::Attachment(&on_secret),
        Subject::Attachment(&on_comment),
        Subject::Person,
        Subject::ProjectFile,
    ];
    let mut agent_hidden = 0;
    for reader in [Reader::Person, Reader::Agent] {
        let sight = Sight::of(reader, &columns);
        for subject in subjects {
            let whole = sight.sees(&head, None, subject).expect("whole-head check");
            let pinned = sight
                .sees_at(&s.work, at, None, subject)
                .await
                .expect("pinned check");
            assert_eq!(pinned, whole, "{reader:?} on {subject:?}");
            if reader == Reader::Agent && !pinned {
                agent_hidden += 1;
            }
        }
    }
    // The private card, its comment, question, answer, and the files on it
    // and on its comment: the comparison above held something to hide.
    assert_eq!(agent_hidden, 6, "an agent sees nothing on a private card");
}

/// A file on an answer is on the card the answered question is on: on a
/// private card an agent never sees it, through the pinned check as through
/// the whole-head check.
#[tokio::test]
async fn a_file_on_an_answer_on_a_private_card_is_hidden_from_an_agent() {
    let s = stores().await;
    let secret = card(&s, "secret", "ideas").await;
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
    let on_answer = attach(&s, &answered.id).await;
    let columns = board_columns(&s.settings).await.expect("columns");
    let at = s.work.high_water().await.expect("pin");
    let head = s.work.head_at(at).await.expect("head");
    let subject = Subject::Attachment(&on_answer);

    let agent = Sight::of(Reader::Agent, &columns);
    let whole = agent.sees(&head, None, subject).expect("whole-head check");
    let pinned = agent
        .sees_at(&s.work, at, None, subject)
        .await
        .expect("pinned check");
    assert!(!whole, "the whole-head check hides it");
    assert_eq!(pinned, whole, "an agent on a file on a private answer");

    // Control: the person sees it, so the file is really there to hide.
    let person = Sight::of(Reader::Person, &columns);
    assert!(
        person
            .sees_at(&s.work, at, None, subject)
            .await
            .expect("pinned check")
    );
}

/// A decision `settings.db` holds on a request moves its card to the decided
/// column before the answer lands. The pinned check lays that decision over
/// the card exactly as the whole-head check does, for the card, an entry on it
/// and a file on it: here it takes a private card into an open column.
#[tokio::test]
async fn the_pinned_check_follows_a_decision_ahead_as_the_whole_head_check() {
    use hylla_settings::SettingsDecision;
    use hylla_work::settings_request::{DecisionsAhead, decided_column};
    use hylla_work::{AskedChange, NewQuestion, WorkLimits};

    let s = stores().await;
    let secret = card(&s, "secret", "ideas").await;
    let said = entry(&s, "c", WorkNodeKind::Comment, WorkEdgeKind::On, &secret.id).await;
    let on_secret = attach(&s, &secret.id).await;
    let copy = s.settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set("probe.ahead", &serde_json::json!(true))
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("compare");
    let limits = WorkLimits::resolve(&cascade()).expect("limits");
    let asked = s
        .work
        .ask_settings(
            &secret.id,
            NewQuestion {
                key: "ahead".to_owned(),
                author: agent(),
                title: "Approve changing Probe?".to_owned(),
                body: "One setting.".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            AskedChange {
                reason: None,
                calls: Vec::new(),
                changes: changes.clone(),
            },
            &limits,
        )
        .await
        .expect("ask");
    // Recorded in settings.db alone: the answer and the move are still ahead.
    s.settings
        .settings_request_decide(asked.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record the decision");
    let columns = board_columns(&s.settings).await.expect("columns");
    let done = decided_column(&s.settings).await.expect("decided column");
    assert!(
        !columns.is_private(&done),
        "the decided column must be open, or no answer flips: {done}"
    );
    let at = s.work.high_water().await.expect("pin");
    let head = s.work.head_at(at).await.expect("head");
    let ahead = DecisionsAhead::read(&s.work, &head, &s.settings)
        .await
        .expect("decisions ahead");
    assert!(
        ahead.on_card(&secret.id).is_some(),
        "the decision is ahead on the card: {ahead:?}"
    );

    let sight = Sight::of(Reader::Agent, &columns);
    for subject in [
        Subject::Card(&secret.id),
        Subject::Entry(&said.id),
        Subject::Entry(&asked.id),
        Subject::Attachment(&on_secret),
    ] {
        let whole = sight
            .sees(&head, Some(&ahead), subject)
            .expect("whole-head check");
        let pinned = sight
            .sees_at(&s.work, at, Some(&ahead), subject)
            .await
            .expect("pinned check");
        assert_eq!(pinned, whole, "an agent on {subject:?} with the decision");
        assert!(pinned, "the decision takes {subject:?} into {done}");
        let before = sight
            .sees_at(&s.work, at, None, subject)
            .await
            .expect("pinned check");
        assert!(!before, "without the decision {subject:?} is private");
    }
}

/// An archived card is never offered, so its row is never read: archiving
/// more cards leaves what a pick of open cards reads unchanged.
#[tokio::test]
async fn open_cards_at_reads_no_archived_card_row() {
    let s = stores().await;
    let open = card(&s, "open", "backlog").await;
    let columns = board_columns(&s.settings).await.expect("columns");
    let names: Vec<String> = columns.list().iter().map(|c| c.name.clone()).collect();
    let mut measured: Vec<(usize, u64)> = Vec::new();
    let mut made = 0;
    for archived in [0, 16, 64] {
        for index in made..archived {
            let shelved = card(&s, &format!("shelved-{index}"), "backlog").await;
            s.work
                .archive_card(&shelved, agent())
                .await
                .expect("archived");
        }
        made = archived;
        let at = s.work.high_water().await.expect("pin");
        let before = s.work.reader_payload_row_count().expect("observer");
        for reader in [Reader::Agent, Reader::Person] {
            let cards = Sight::of(reader, &columns)
                .open_cards_at(&s.work, &names, at)
                .await
                .expect("open cards");
            let ids: Vec<NodeId> = cards.into_iter().map(|c| c.id).collect();
            assert_eq!(ids, vec![open.id.clone()], "{reader:?} beside {archived}");
        }
        measured.push((
            archived,
            s.work.reader_payload_row_count().expect("observer") - before,
        ));
    }
    let (_, alone) = measured[0];
    for &(archived, rows) in &measured {
        assert_eq!(
            rows, alone,
            "beside {archived} archived cards the pick read {rows} rows: {measured:?}"
        );
    }
}

/// The pinned check reads the target's card and nothing of any other card,
/// so its cost is the same on a board of any size.
#[tokio::test]
async fn the_pinned_check_reads_no_row_of_another_card() {
    let s = stores().await;
    let secret = card(&s, "secret", "ideas").await;
    let said = entry(&s, "c", WorkNodeKind::Comment, WorkEdgeKind::On, &secret.id).await;
    let on_comment = attach(&s, &said.id).await;
    let columns = board_columns(&s.settings).await.expect("columns");
    let sight = Sight::of(Reader::Agent, &columns);
    let mut measured: Vec<(usize, u64)> = Vec::new();
    let mut made = 0;
    for unrelated in [0, 16, 64] {
        for index in made..unrelated {
            let other = card(&s, &format!("other-{index}"), "backlog").await;
            entry(
                &s,
                &format!("other-thread-{index}"),
                WorkNodeKind::Comment,
                WorkEdgeKind::On,
                &other.id,
            )
            .await;
        }
        made = unrelated;
        let at = s.work.high_water().await.expect("pin");
        let before = s.work.reader_payload_row_count().expect("observer");
        for subject in [
            Subject::Card(&secret.id),
            Subject::Entry(&said.id),
            Subject::Attachment(&on_comment),
        ] {
            assert!(
                !sight
                    .sees_at(&s.work, at, None, subject)
                    .await
                    .expect("pinned check"),
                "an agent never sees {subject:?}"
            );
        }
        measured.push((
            unrelated,
            s.work.reader_payload_row_count().expect("observer") - before,
        ));
    }
    let (_, alone) = measured[0];
    for &(unrelated, rows) in &measured {
        assert_eq!(
            rows, alone,
            "beside {unrelated} other cards the check read {rows} rows: {measured:?}"
        );
    }
}

/// An agent's open cards are those outside the person's private columns,
/// never an archived one; the person's are all of them.
#[tokio::test]
async fn open_cards_are_only_the_ones_the_reader_sees() {
    let s = stores().await;
    let open = card(&s, "open", "backlog").await;
    let secret = card(&s, "secret", "ideas").await;
    let shelved = card(&s, "shelved", "backlog").await;
    s.work
        .archive_card(&shelved, agent())
        .await
        .expect("archived");
    let columns = board_columns(&s.settings).await.expect("columns");
    let names: Vec<String> = columns.list().iter().map(|c| c.name.clone()).collect();
    let at = s.work.high_water().await.expect("pin");
    let ids = |cards: Vec<WorkNode>| {
        let mut ids: Vec<NodeId> = cards.into_iter().map(|c| c.id).collect();
        ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        ids
    };
    let agent = Sight::of(Reader::Agent, &columns)
        .open_cards_at(&s.work, &names, at)
        .await
        .expect("agent's cards");
    assert_eq!(ids(agent), vec![open.id.clone()]);
    let person = Sight::of(Reader::Person, &columns)
        .open_cards_at(&s.work, &names, at)
        .await
        .expect("person's cards");
    let mut both = vec![open.id.clone(), secret.id.clone()];
    both.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    assert_eq!(ids(person), both);
}
