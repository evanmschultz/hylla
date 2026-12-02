//! An ended agent's unfinished duties are marked, and each card holding one
//! gets one addressed comment, in one write per card. Real SQLite for the work
//! graph and the settings; the lock read is a stand-in, so no session or
//! process is started.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_settings::{
    AgentTypeDeclaration, AgentTypeFreshOrKept, BoardNames, BoardQueue, BoardSettled,
    NewAgentRecord, QueueStateMeans, SettingsDb, SettingsError, ShortId, WhenCutOff,
    shipped_board_queue, shipped_board_settled,
};
use hylla_work::queue_holder::{HolderObservation, HolderUnknown};
use hylla_work::{
    Assignment, AssignmentRecord, AssignmentSet, Author, BoardColumns, DEVELOPER, DeclaredColumns,
    EndedHolder, EndedMarks, HolderEnded, NewCard, NoNotice, QueueRules, Reader, Sight,
    WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind, ended_notice,
};
use time::OffsetDateTime;

/// The columns every queue call goes by, with the one a freed card moves into.
static BOARD_COLUMNS: LazyLock<BoardColumns> = LazyLock::new(board_columns);

/// The shipped settled columns.
static SETTLED: LazyLock<BoardSettled> = LazyLock::new(settled);

fn board_columns() -> BoardColumns {
    BoardColumns::new(["ready", "running", "vault"], &BTreeSet::new())
}

fn settled() -> BoardSettled {
    shipped_board_settled().expect("the seed")
}

/// The ended agent's board name.
const GONE: &str = "b-gone";

/// The name the marks and comments are written as.
const WRITER: &str = "queue";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
}

async fn settings() -> SettingsDb {
    SettingsDb::open_in_memory().await.expect("settings")
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

/// The shipped queue, held by `orch`, declaring no event, so a write lands
/// the row alone.
fn queue() -> BoardQueue {
    let mut quiet = shipped_board_queue().expect("the shipped queue");
    quiet.triggers.clear();
    quiet
}

fn state(means: QueueStateMeans) -> String {
    queue()
        .states
        .iter()
        .find(|s| s.means == means)
        .expect("declared")
        .name
        .clone()
}

/// What agents see: `vault` is the person's alone.
fn agents() -> Sight {
    Sight::new(Reader::Agent, BTreeSet::from(["vault".to_owned()]))
}

/// Everyone a test assigns to.
fn known() -> Vec<String> {
    [GONE, "b-an1", "b-an2", "b-an3"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

async fn card_in(work: &WorkGraph, key: &str, column: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("orch").expect("author"),
            title: format!("Title of {key}"),
            column: column.to_owned(),
            body: format!("Body of {key}"),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["ready", "vault"]).expect("columns"),
    )
    .await
    .expect("card")
}

/// Writes `set` over `base`, as the queue's holder, seeing every column.
async fn write(work: &WorkGraph, set: AssignmentSet, base: Option<uuid::Uuid>) -> Assignment {
    let (declared, sight, names) = (
        queue(),
        Sight::new(Reader::Agent, BTreeSet::new()),
        BoardNames::default(),
    );
    work.assignment_set(
        set,
        base,
        QueueRules {
            queue: &declared,
            sight: &sight,
            names: &names,
            columns: &BOARD_COLUMNS,
            settled: &SETTLED,
        },
        &known(),
        &limits(),
    )
    .await
    .expect("assigned")
}

/// A first write of `duty` on `card`, waiting.
async fn assign(
    work: &WorkGraph,
    card: &WorkNode,
    duty: Option<&str>,
    owner: &str,
    assignee: &str,
) -> Assignment {
    write(
        work,
        AssignmentSet {
            card: card.id.clone(),
            duty: duty.map(str::to_owned),
            owner: Some(owner.to_owned()),
            assignee: Some(assignee.to_owned()),
            rank: Some(1),
            state: state(QueueStateMeans::Waiting),
            blocked_by: Vec::new(),
            scope: "the scope".to_owned(),
            author: Author::new("orch").expect("author"),
        },
        None,
    )
    .await
}

/// A write over `row`, keeping what `change` leaves.
async fn rewrite(
    work: &WorkGraph,
    row: &Assignment,
    change: impl FnOnce(&mut AssignmentSet),
) -> Assignment {
    let mut set = AssignmentSet {
        card: row.record.card.clone(),
        duty: row.record.duty.clone(),
        owner: row.record.owner.clone(),
        assignee: row.record.assignee.clone(),
        rank: row.record.rank,
        state: row.record.state.clone(),
        blocked_by: row.record.blocked_by.clone(),
        scope: row.scope.clone(),
        author: Author::new("orch").expect("author"),
    };
    change(&mut set);
    write(work, set, Some(row.version)).await
}

/// `duty` on `card` as it stands now.
async fn row(work: &WorkGraph, card: &WorkNode, duty: Option<&str>) -> Assignment {
    work.assignment(&card.id, duty)
        .await
        .expect("read")
        .expect("there")
}

/// Every comment on `card` saying the ended agent ended, oldest first.
async fn notices(work: &WorkGraph, card: &WorkNode) -> Vec<WorkNode> {
    let head = work.head().await.expect("head");
    head.sources_into(&card.id, WorkEdgeKind::On)
        .iter()
        .map(|id| head.node(id).expect("node"))
        .filter(|node| {
            node.kind == WorkNodeKind::Comment
                && node.body.starts_with(&format!("{GONE} has ended"))
        })
        .collect()
}

/// Every such comment on the board.
async fn every_notice(work: &WorkGraph) -> Vec<WorkNode> {
    let head = work.head().await.expect("head");
    head.ids_of(WorkNodeKind::Comment)
        .iter()
        .map(|id| head.node(id).expect("node"))
        .filter(|node| node.body.starts_with(&format!("{GONE} has ended")))
        .collect()
}

/// A lock read that finds every lock free.
fn all_free(_: &[String]) -> HolderObservation {
    HolderObservation::Free
}

/// A lock read that finds `orch`'s lock held and every other free.
fn orch_held(session: &[String]) -> HolderObservation {
    if session.iter().any(|name| name == "orch") {
        HolderObservation::Held
    } else {
        HolderObservation::Free
    }
}

/// One call for the ended agent, as [`WRITER`], under `queue`.
async fn mark_with<L>(
    work: &WorkGraph,
    settings: &SettingsDb,
    lock: L,
    ending: &str,
    queue: Option<&BoardQueue>,
    also_developer: bool,
    writer: &str,
) -> Result<EndedMarks, WorkError>
where
    L: Fn(&[String]) -> HolderObservation,
{
    let writer = Author::new(writer).expect("writer");
    let sight = agents();
    work.mark_ended_holder(
        settings,
        lock,
        EndedHolder {
            name: GONE,
            ending,
            writer: &writer,
            queue,
            sight: &sight,
            also_developer,
        },
    )
    .await
}

/// One call under the queue held by `orch`.
async fn mark<L>(work: &WorkGraph, settings: &SettingsDb, lock: L, ending: &str) -> EndedMarks
where
    L: Fn(&[String]) -> HolderObservation,
{
    mark_with(work, settings, lock, ending, Some(&queue()), false, WRITER)
        .await
        .expect("marked")
}

/// The mark the ended agent left on `duty` of `card`.
async fn mark_on(work: &WorkGraph, card: &WorkNode, duty: Option<&str>) -> Option<HolderEnded> {
    row(work, card, duty).await.record.holder_ended
}

/// An ended owner's duty and an ended assignee's duty are both marked. A
/// finished duty of the ended agent is not, and a duty of another name is not.
#[tokio::test]
async fn ended_holder_marks_the_unfinished_duties_it_owned_or_did() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let on = card_in(&work, "on", "ready").await;
    let done = card_in(&work, "done", "ready").await;
    let other = card_in(&work, "other", "ready").await;
    assign(&work, &on, None, GONE, "b-an1").await;
    assign(&work, &on, Some("check"), "orch", GONE).await;
    let finished = assign(&work, &done, None, "orch", GONE).await;
    rewrite(&work, &finished, |set| {
        set.state = state(QueueStateMeans::Finished);
    })
    .await;
    assign(&work, &other, None, "orch", "b-an2").await;

    let marks = mark(&work, &settings, all_free, "end-1").await;
    assert!(!marks.held_again, "{marks:?}");
    assert_eq!(marks.unreadable, 0);
    assert_eq!(
        marks.cards.len(),
        1,
        "only the card with open work: {marks:?}"
    );
    assert_eq!(marks.cards[0].card, on.id);
    assert_eq!(
        marks.cards[0].duties,
        [
            row(&work, &on, None).await.id,
            row(&work, &on, Some("check")).await.id,
        ]
    );

    for duty in [None, Some("check")] {
        let mark = mark_on(&work, &on, duty)
            .await
            .unwrap_or_else(|| panic!("{duty:?} is marked"));
        assert_eq!(mark.name, GONE);
        assert_eq!(mark.ending, "end-1");
    }
    assert_eq!(mark_on(&work, &done, None).await, None, "finished");
    assert_eq!(mark_on(&work, &other, None).await, None, "another name's");
}

/// Two duties on one card give one comment naming both; two cards give two.
#[tokio::test]
async fn ended_holder_one_comment_per_card_names_each_duty() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let first = card_in(&work, "first", "ready").await;
    let second = card_in(&work, "second", "ready").await;
    assign(&work, &first, None, "orch", GONE).await;
    assign(&work, &first, Some("check"), "orch", GONE).await;
    assign(&work, &second, None, "orch", GONE).await;

    let marks = mark(&work, &settings, all_free, "end-1").await;
    assert_eq!(marks.cards.len(), 2, "{marks:?}");

    let on_first = notices(&work, &first).await;
    assert_eq!(on_first.len(), 1, "{on_first:?}");
    assert_eq!(
        on_first[0].body,
        ended_notice(GONE, &[None, Some("check".to_owned())], true)
    );
    assert!(
        on_first[0].body.contains("the card's duty, check"),
        "{}",
        on_first[0].body
    );
    assert_eq!(on_first[0].to, [DEVELOPER]);
    assert_eq!(on_first[0].notify, Some(true));
    assert_eq!(on_first[0].author.as_str(), WRITER);
    assert!(on_first[0].sent_at.is_some());
    let head = work.head().await.expect("head");
    assert!(
        head.ids_of(WorkNodeKind::QueueEvent).is_empty(),
        "the notice writes no queue event"
    );
    let edges = head.edges_from(&on_first[0].id).expect("edges");
    assert!(
        edges.iter().any(|edge| edge.kind == WorkEdgeKind::On),
        "control: {edges:?}"
    );
    assert!(
        edges.iter().all(|edge| edge.kind != WorkEdgeKind::CausedBy),
        "the notice is caused by no event: {edges:?}"
    );

    let on_second = notices(&work, &second).await;
    assert_eq!(on_second.len(), 1, "{on_second:?}");
    assert_eq!(on_second[0].body, ended_notice(GONE, &[None], true));
    assert_eq!(every_notice(&work).await.len(), 2);
}

/// Nobody holds the queue's name: the developer is told and the work is
/// orphaned. The same with no queue, and with the ended name holding the
/// queue. A held holder is the control.
#[tokio::test]
async fn ended_holder_with_no_one_holding_the_queue_the_developer_hears_and_it_is_orphaned() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let on = card_in(&work, "on", "ready").await;
    assign(&work, &on, None, "orch", GONE).await;
    let orphaned = |mark: Option<HolderEnded>, ending: &str| {
        let mark = mark.expect("marked");
        assert_eq!(mark.ending, ending);
        assert_eq!(mark.told, [DEVELOPER], "{mark:?}");
        assert!(mark.orphaned, "{mark:?}");
    };

    let marks = mark(&work, &settings, all_free, "end-1").await;
    assert!(marks.cards[0].orphaned, "{marks:?}");
    assert_eq!(marks.cards[0].told, [DEVELOPER]);
    orphaned(mark_on(&work, &on, None).await, "end-1");
    assert_eq!(notices(&work, &on).await[0].to, [DEVELOPER]);
    assert!(
        notices(&work, &on).await[0]
            .body
            .ends_with("Nobody holds the queue, so this card is orphaned.")
    );

    mark_with(&work, &settings, orch_held, "end-2", None, false, WRITER)
        .await
        .expect("no queue");
    orphaned(mark_on(&work, &on, None).await, "end-2");

    let mut own = queue();
    own.holds_by = hylla_settings::HoldsBy::one(GONE);
    mark_with(
        &work,
        &settings,
        all_free,
        "end-3",
        Some(&own),
        false,
        WRITER,
    )
    .await
    .expect("its own queue");
    orphaned(mark_on(&work, &on, None).await, "end-3");

    mark(&work, &settings, orch_held, "end-4").await;
    let held = mark_on(&work, &on, None).await.expect("marked");
    assert!(!held.orphaned, "control: a held holder: {held:?}");
    assert_eq!(notices(&work, &on).await.len(), 4);
}

/// The queue's holder holds its name: it is told, and the work is not
/// orphaned. Asked to, the developer is told too.
#[tokio::test]
async fn ended_holder_a_held_queue_holder_hears_and_the_developer_too_when_asked() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let on = card_in(&work, "on", "ready").await;
    assign(&work, &on, None, "orch", GONE).await;

    mark(&work, &settings, orch_held, "end-1").await;
    let told = notices(&work, &on).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].to, ["orch"]);
    assert_eq!(told[0].body, ended_notice(GONE, &[None], false));
    let mark_one = mark_on(&work, &on, None).await.expect("marked");
    assert_eq!(mark_one.told, ["orch"]);
    assert!(!mark_one.orphaned);

    mark_with(
        &work,
        &settings,
        orch_held,
        "end-2",
        Some(&queue()),
        true,
        WRITER,
    )
    .await
    .expect("marked");
    let told = notices(&work, &on).await;
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(
        told.iter().any(|line| line.to == ["orch", DEVELOPER]),
        "{told:?}"
    );
    assert_eq!(
        mark_on(&work, &on, None).await.expect("marked").told,
        ["orch", DEVELOPER]
    );
}

/// Settings with one stored agent type, and that type's id.
async fn with_type(db: &SettingsDb) -> String {
    let declared = AgentTypeDeclaration {
        name: "builder".to_owned(),
        constitutions: Vec::new(),
        lagom_limit: "builder".to_owned(),
        profile: String::new(),
        prompt_parts: Vec::new(),
        skills: Vec::new(),
        naming_rule: "{type}-{n}".to_owned(),
        start_folder_rule: "a fresh folder".to_owned(),
        working_folder_rule: "a lent checkout".to_owned(),
        when_cut_off: WhenCutOff::Offer,
        fresh_or_kept: AgentTypeFreshOrKept::FollowBoard,
        model: String::new(),
    };
    db.agent_type_upsert(None, &declared.stated())
        .await
        .expect("a stored type")
        .id
}

fn at(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds).expect("a time")
}

/// Saves an agent named `name` under `short_id`; it starts out starting.
async fn started(db: &SettingsDb, type_id: &str, short_id: &str, name: &str) -> ShortId {
    let agent = NewAgentRecord {
        short_id: ShortId::parse(short_id).expect("a short id"),
        name: name.to_owned(),
        type_id: type_id.to_owned(),
        terminal: Some(format!("term-{short_id}")),
        start_folder: Utf8PathBuf::from(format!("/agents/{short_id}")),
        hylla_made_start_folder: true,
        working_folder: None,
        started_at: at(1_800_000_000),
        host: None,
    };
    db.agent_record_save(&agent).await.expect("saved");
    agent.short_id
}

/// Another agent holds the ended name now, or the lock cannot say it is free:
/// nothing is marked, no comment is written, and the result says so. Once that
/// agent ends, the call marks.
#[tokio::test]
async fn ended_holder_a_name_held_again_marks_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let type_id = with_type(&settings).await;
    let on = card_in(&work, "on", "ready").await;
    let before = assign(&work, &on, None, "orch", GONE).await;
    let id = started(&settings, &type_id, "aaaaaa", GONE).await;
    settings
        .agent_record_mark_living(&id)
        .await
        .expect("living");

    let marks = mark(&work, &settings, all_free, "end-1").await;
    assert!(marks.held_again, "{marks:?}");
    assert!(marks.cards.is_empty(), "{marks:?}");
    let unknown = |_: &[String]| HolderObservation::Unknown(HolderUnknown::Missing);
    settings
        .agent_record_mark_ended(&id, at(1_800_000_100))
        .await
        .expect("ended");
    assert!(
        mark(&work, &settings, unknown, "end-1").await.held_again,
        "a lock that cannot answer holds the name"
    );
    assert_eq!(row(&work, &on, None).await.version, before.version);
    assert!(every_notice(&work).await.is_empty());

    let marks = mark(&work, &settings, all_free, "end-1").await;
    assert!(!marks.held_again, "control: {marks:?}");
    assert_eq!(marks.cards.len(), 1, "control: {marks:?}");
    assert!(mark_on(&work, &on, None).await.is_some(), "control");
}

/// A second call with the same ending writes no comment and changes no row. A
/// call with a new ending marks and tells again.
#[tokio::test]
async fn ended_holder_the_same_ending_twice_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let on = card_in(&work, "on", "ready").await;
    let other = card_in(&work, "other", "ready").await;
    assign(&work, &on, None, "orch", GONE).await;
    assign(&work, &other, None, GONE, "b-an1").await;

    let first = mark(&work, &settings, all_free, "end-1").await;
    assert_eq!(first.cards.len(), 2, "control: {first:?}");
    let versions = [
        row(&work, &on, None).await.version,
        row(&work, &other, None).await.version,
    ];
    assert_eq!(every_notice(&work).await.len(), 2, "control");

    let again = mark(&work, &settings, all_free, "end-1").await;
    assert!(again.cards.is_empty(), "{again:?}");
    assert!(!again.held_again);
    assert_eq!(
        [
            row(&work, &on, None).await.version,
            row(&work, &other, None).await.version,
        ],
        versions
    );
    assert_eq!(every_notice(&work).await.len(), 2);

    let anew = mark(&work, &settings, all_free, "end-2").await;
    assert_eq!(anew.cards.len(), 2, "{anew:?}");
    assert_ne!(row(&work, &on, None).await.version, versions[0]);
    assert_eq!(
        mark_on(&work, &on, None).await.expect("marked").ending,
        "end-2"
    );
    assert_eq!(every_notice(&work).await.len(), 4);
}

/// A stored record with the mark is read past by a reader that does not know
/// the mark, and read back whole by one that does. A record stored before the
/// mark reads with none.
#[test]
fn ended_holder_the_mark_is_read_past_by_an_older_reader() {
    #[derive(serde::Deserialize)]
    struct OlderRecord {
        card: String,
        state: String,
        at: String,
    }
    let record = AssignmentRecord {
        card: serde_json::from_value(serde_json::json!("hylla.work@main/card/plan"))
            .expect("a card id"),
        duty: None,
        owner: Some("orch".to_owned()),
        assignee: Some(GONE.to_owned()),
        rank: Some(1),
        state: state(QueueStateMeans::Waiting),
        blocked_by: Vec::new(),
        note: None,
        held_by: None,
        started_by: None,
        offer: None,
        holder_ended: Some(HolderEnded {
            name: GONE.to_owned(),
            ending: "aaaaaa".to_owned(),
            told: vec!["orch".to_owned()],
            orphaned: false,
            at: "2026-10-31T12:00:00Z".to_owned(),
        }),
        at: "2026-10-31T12:00:00Z".to_owned(),
    };
    let stored = serde_json::to_value(&record).expect("stored");
    assert!(stored.get("holder_ended").is_some(), "control: {stored}");

    let older: OlderRecord = serde_json::from_value(stored.clone()).expect("read past");
    assert_eq!(older.card, record.card.as_str());
    assert_eq!(older.state, record.state);
    assert_eq!(older.at, record.at);
    let back: AssignmentRecord = serde_json::from_value(stored.clone()).expect("read back");
    assert_eq!(back, record);

    let mut before = stored;
    before
        .as_object_mut()
        .expect("an object")
        .remove("holder_ended");
    let read: AssignmentRecord = serde_json::from_value(before).expect("an old row");
    assert_eq!(read.holder_ended, None);
    assert_eq!(
        read,
        AssignmentRecord {
            holder_ended: None,
            ..record
        }
    );
}

/// A write that changes the assignee or the owner drops the mark; one that
/// keeps the owner and the assignee keeps it; a report keeps it.
#[tokio::test]
async fn ended_holder_the_mark_stays_with_the_same_hands() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let on = card_in(&work, "on", "ready").await;
    let owned = card_in(&work, "owned", "ready").await;
    assign(&work, &on, None, GONE, "b-an1").await;
    assign(&work, &owned, None, "orch", GONE).await;
    mark(&work, &settings, all_free, "end-1").await;

    let other_hands = row(&work, &owned, None).await;
    assert!(
        other_hands.record.holder_ended.is_some(),
        "control: {other_hands:?}"
    );
    let reowned = rewrite(&work, &other_hands, |set| {
        set.owner = Some("b-an2".to_owned());
    })
    .await;
    assert_eq!(reowned.record.owner.as_deref(), Some("b-an2"), "control");
    assert_eq!(reowned.record.assignee.as_deref(), Some(GONE), "control");
    assert_eq!(reowned.record.holder_ended, None, "a new owner drops it");

    let marked = row(&work, &on, None).await;
    let kept_mark = marked.record.holder_ended.clone();
    assert!(kept_mark.is_some(), "control: {marked:?}");

    let (declared, sight, names) = (
        queue(),
        Sight::new(Reader::Agent, BTreeSet::new()),
        BoardNames::default(),
    );
    let started = work
        .assignment_report(
            "b-an1",
            &marked.id,
            marked.version,
            &state(QueueStateMeans::Active),
            None,
            QueueRules {
                queue: &declared,
                sight: &sight,
                names: &names,
                columns: &BOARD_COLUMNS,
                settled: &SETTLED,
            },
            &limits(),
        )
        .await
        .expect("reported");
    assert_eq!(started.record.holder_ended, kept_mark, "a report keeps it");

    let ranked = rewrite(&work, &started, |set| set.rank = Some(2)).await;
    assert_eq!(ranked.record.rank, Some(2), "control");
    assert_eq!(
        ranked.record.holder_ended, kept_mark,
        "the same hands keep it"
    );

    let handed = rewrite(&work, &ranked, |set| {
        set.assignee = Some("b-an3".to_owned());
    })
    .await;
    assert_eq!(handed.record.assignee.as_deref(), Some("b-an3"), "control");
    assert_eq!(handed.record.holder_ended, None, "new hands drop it");
}

/// An archived card's duties are marked with no comment. A card in a column
/// agents may not see is told to the developer alone, while a public card in
/// the same call is told to the queue's holder.
#[tokio::test]
async fn ended_holder_an_archived_card_takes_no_comment_and_a_private_one_tells_the_developer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let shelved = card_in(&work, "shelved", "ready").await;
    assign(&work, &shelved, None, "orch", GONE).await;
    work.archive_card(&shelved, Author::new("orch").expect("author"))
        .await
        .expect("archived");
    let secret = card_in(&work, "secret", "vault").await;
    assign(&work, &secret, None, "orch", GONE).await;
    let open_card = card_in(&work, "open", "ready").await;
    assign(&work, &open_card, None, "orch", GONE).await;

    let marks = mark(&work, &settings, orch_held, "end-1").await;
    assert_eq!(marks.cards.len(), 3, "{marks:?}");
    let of = |card: &WorkNode| {
        marks
            .cards
            .iter()
            .find(|done| done.card == card.id)
            .expect("in the result")
            .clone()
    };

    let archived = of(&shelved);
    assert_eq!(archived.no_notice, Some(NoNotice::CardArchived));
    assert!(archived.told.is_empty());
    let shelved_mark = mark_on(&work, &shelved, None).await.expect("marked");
    assert!(shelved_mark.told.is_empty(), "{shelved_mark:?}");
    assert!(notices(&work, &shelved).await.is_empty());

    assert_eq!(of(&secret).told, [DEVELOPER]);
    assert!(!of(&secret).orphaned, "the receivers' answer stands");
    let private = notices(&work, &secret).await;
    assert_eq!(private.len(), 1, "{private:?}");
    assert_eq!(private[0].to, [DEVELOPER]);
    assert_eq!(
        mark_on(&work, &secret, None).await.expect("marked").told,
        [DEVELOPER],
        "the stored mark names who was told"
    );

    let public = notices(&work, &open_card).await;
    assert_eq!(public.len(), 1, "control: {public:?}");
    assert_eq!(public[0].to, ["orch"], "control");
    assert_eq!(
        mark_on(&work, &open_card, None).await.expect("marked").told,
        ["orch"],
        "control"
    );
    assert_eq!(every_notice(&work).await.len(), 2);
}

/// A card deleted since its duty was set: the duty is marked with no comment.
#[tokio::test]
async fn ended_holder_a_deleted_cards_duty_is_marked_with_no_comment() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let gone = card_in(&work, "gone", "ready").await;
    assign(&work, &gone, None, "orch", GONE).await;
    work.delete_card(&gone).await.expect("deleted");

    let marks = mark(&work, &settings, orch_held, "end-1").await;
    assert_eq!(marks.cards.len(), 1, "{marks:?}");
    assert_eq!(marks.cards[0].no_notice, Some(NoNotice::CardGone));
    assert!(marks.cards[0].told.is_empty());
    let mark = mark_on(&work, &gone, None).await.expect("marked");
    assert!(mark.told.is_empty(), "{mark:?}");
    assert!(every_notice(&work).await.is_empty());
}

/// A duty row that cannot be read is left unmarked and counted; the duty
/// beside it that reads is marked and told.
#[tokio::test]
async fn ended_holder_an_unreadable_row_is_counted_and_skipped() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let on = card_in(&work, "on", "ready").await;
    let template = assign(&work, &on, None, "orch", GONE).await;

    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let template_row = work
        .storage()
        .get_node(&scope, &template.id)
        .await
        .expect("template duty");
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin");
    let mut broken = cloned(
        &template_row,
        &artifact,
        "assignment",
        &format!("{}broken", duty_key(&on.id)),
        1,
        at,
        |_| {},
    );
    broken.core.content = Some("not a duty".to_owned());
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![broken],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("broken row");

    let marks = mark(&work, &settings, all_free, "end-1").await;
    assert_eq!(marks.unreadable, 1, "the broken row is counted: {marks:?}");
    assert_eq!(marks.cards.len(), 1, "control: {marks:?}");
    assert_eq!(marks.cards[0].duties, std::slice::from_ref(&template.id));
    assert!(mark_on(&work, &on, None).await.is_some(), "control");
    assert_eq!(notices(&work, &on).await.len(), 1);
}

/// Two cards with a duty of the ended agent each; the row of `broken` is then
/// stored as content no reader decodes. Returns the readable card, the broken
/// one, and each duty as it stood before.
async fn a_board_with_a_broken_card(
    dir: &tempfile::TempDir,
    work: &WorkGraph,
) -> (WorkNode, WorkNode, Assignment, Assignment) {
    let good = card_in(work, "good", "ready").await;
    let broken = card_in(work, "broken", "ready").await;
    let good_duty = assign(work, &good, None, "orch", GONE).await;
    let broken_duty = assign(work, &broken, None, "orch", GONE).await;
    let changed = rusqlite::Connection::open(dir.path().join("work.db"))
        .expect("a plain connection")
        .execute(
            "UPDATE nodes SET content = 'not a card' WHERE node_id = ?1",
            [broken.id.as_str()],
        )
        .expect("a card row written around the store");
    assert!(changed >= 1, "control: a card row to break");
    assert!(
        work.node(&broken.id).await.is_err(),
        "control: the card row cannot be read"
    );
    assert!(work.node(&good.id).await.is_ok(), "control");
    (good, broken, good_duty, broken_duty)
}

/// A card row that cannot be read stops only its own duty: the call goes on,
/// the other card's duty is marked and told, and the broken card's duty is left
/// unwritten, counted, and not reported as on a gone card.
#[tokio::test]
async fn ended_holder_an_unreadable_card_is_counted_and_the_other_cards_go_on() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let (good, broken, good_duty, broken_duty) = a_board_with_a_broken_card(&dir, &work).await;

    let marks = mark(&work, &settings, all_free, "end-1").await;
    assert_eq!(marks.unreadable, 1, "the broken card's duty: {marks:?}");
    assert_eq!(marks.cards.len(), 1, "{marks:?}");
    assert_eq!(marks.cards[0].card, good.id);
    assert_eq!(marks.cards[0].duties, std::slice::from_ref(&good_duty.id));
    assert_eq!(marks.cards[0].no_notice, None, "{marks:?}");
    assert!(
        marks
            .cards
            .iter()
            .all(|done| done.card != broken.id && done.no_notice != Some(NoNotice::CardGone)),
        "an unreadable card is not a gone card: {marks:?}"
    );

    assert!(mark_on(&work, &good, None).await.is_some(), "control");
    assert_eq!(notices(&work, &good).await.len(), 1);
    let left = row(&work, &broken, None).await;
    assert_eq!(left.version, broken_duty.version, "nothing written on it");
    assert_eq!(left.record.holder_ended, None);
    assert_eq!(every_notice(&work).await.len(), 1);
}

/// A second call after an unreadable card marks nothing again and writes no
/// second notice; the broken card's duty is counted again, since it is still
/// unmarked.
#[tokio::test]
async fn ended_holder_a_second_call_past_an_unreadable_card_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let (good, broken, _, broken_duty) = a_board_with_a_broken_card(&dir, &work).await;
    let first = mark(&work, &settings, all_free, "end-1").await;
    assert_eq!(first.cards.len(), 1, "control: {first:?}");
    let marked = row(&work, &good, None).await.version;

    let again = mark(&work, &settings, all_free, "end-1").await;
    assert!(again.cards.is_empty(), "{again:?}");
    assert!(!again.held_again);
    assert_eq!(again.unreadable, 1, "{again:?}");
    assert_eq!(row(&work, &good, None).await.version, marked);
    assert_eq!(row(&work, &broken, None).await.version, broken_duty.version);
    assert_eq!(notices(&work, &good).await.len(), 1);
    assert_eq!(every_notice(&work).await.len(), 1);
}

/// A duty with a blank state fails its own check, so it does not decode: it is
/// counted and left as stored, and the good duty on the other card is marked
/// and told.
#[tokio::test]
async fn ended_holder_a_duty_with_a_blank_state_is_counted_and_left_as_stored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let good = card_in(&work, "good", "ready").await;
    let bad = card_in(&work, "bad", "ready").await;
    let good_duty = assign(&work, &good, None, "orch", GONE).await;

    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let template = work
        .storage()
        .get_node(&scope, &good_duty.id)
        .await
        .expect("template duty");
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin");
    let blank = cloned(
        &template,
        &artifact,
        "assignment",
        &duty_key(&bad.id),
        1,
        at,
        |payload| {
            payload["assignment"]["card"] = serde_json::json!(bad.id.as_str());
            payload["assignment"]["state"] = serde_json::json!("");
        },
    );
    let blank_id = blank.core.id.clone();
    work.storage()
        .apply(ChangeSet {
            scope: scope.clone(),
            nodes: vec![blank],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("a duty with a blank state");
    let before = work
        .storage()
        .get_node(&scope, &blank_id)
        .await
        .expect("the bad duty");

    let marks = mark(&work, &settings, all_free, "end-1").await;
    assert_eq!(marks.unreadable, 1, "the bad duty is counted: {marks:?}");
    assert_eq!(marks.cards.len(), 1, "{marks:?}");
    assert_eq!(marks.cards[0].card, good.id);
    assert_eq!(marks.cards[0].duties, std::slice::from_ref(&good_duty.id));
    assert!(mark_on(&work, &good, None).await.is_some(), "control");
    assert_eq!(notices(&work, &good).await.len(), 1);
    assert!(notices(&work, &bad).await.is_empty());
    assert_eq!(
        work.storage()
            .get_node(&scope, &blank_id)
            .await
            .expect("the bad duty"),
        before,
        "the bad duty is not written"
    );
}

/// `settings.db` cannot say who holds the ended name: the call fails and
/// writes nothing.
#[tokio::test]
async fn ended_holder_a_failed_settings_read_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
    let db = SettingsDb::open(&path).await.expect("settings");
    let type_id = with_type(&db).await;
    started(&db, &type_id, "aaaaaa", GONE).await;
    let on = card_in(&work, "on", "ready").await;
    let before = assign(&work, &on, None, "orch", GONE).await;
    rusqlite::Connection::open(path.as_std_path())
        .expect("a plain connection")
        .execute(
            "UPDATE agent_records SET state = 'paused' WHERE short_id = 'aaaaaa'",
            [],
        )
        .expect("a word written around the store");

    let failed = mark_with(&work, &db, all_free, "x", Some(&queue()), false, WRITER)
        .await
        .expect_err("an unknown state word fails the read");
    assert!(
        matches!(
            &failed,
            WorkError::SettingsRead(source)
                if matches!(**source, SettingsError::UnknownAgentState { .. })
        ),
        "{failed:?}"
    );
    assert_eq!(row(&work, &on, None).await.version, before.version);
    assert!(every_notice(&work).await.is_empty());

    let fresh = settings().await;
    let marks = mark(&work, &fresh, all_free, "end-1").await;
    assert_eq!(
        marks.cards.len(),
        1,
        "control: readable settings mark: {marks:?}"
    );
}

/// A writer that would receive its own notice is refused before any card is
/// written.
#[tokio::test]
async fn ended_holder_the_writer_as_a_receiver_is_refused_and_nothing_is_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let first = card_in(&work, "first", "ready").await;
    let second = card_in(&work, "second", "ready").await;
    let rows = [
        assign(&work, &first, None, "orch", GONE).await,
        assign(&work, &second, None, "orch", GONE).await,
    ];

    let refused = mark_with(
        &work,
        &settings,
        orch_held,
        "end-1",
        Some(&queue()),
        false,
        "orch",
    )
    .await
    .expect_err("the writer would be told");
    assert!(
        matches!(&refused, WorkError::BadRecipient { name, .. } if name == "orch"),
        "{refused:?}"
    );
    assert_eq!(row(&work, &first, None).await.version, rows[0].version);
    assert_eq!(row(&work, &second, None).await.version, rows[1].version);
    assert!(every_notice(&work).await.is_empty());

    let marks = mark(&work, &settings, orch_held, "end-1").await;
    assert_eq!(marks.cards.len(), 2, "control: another writer marks");
}

/// Other cards' duties, each on a card of its own, added to the board at once.
const ADDED_DUTIES: usize = 297;

/// A copy of `template` under its own id and uuid, open at the fixture's write.
fn cloned(
    template: &Node,
    artifact: &ArtifactRef,
    kind: &str,
    key: &str,
    serial: usize,
    at: Snapshot,
    change: impl FnOnce(&mut serde_json::Value),
) -> Node {
    let mut row = template.clone();
    row.core.id = NodeIdBuilder::new(artifact)
        .segment(kind)
        .segment(key.to_owned())
        .build();
    row.core.name = key.into();
    row.version = SnapshotWindow::open(at);
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().expect("template")).expect("json");
    payload["uuid"] = serde_json::json!(format!("00000000-0000-4000-8000-{serial:012x}"));
    change(&mut payload);
    row.core.content = Some(payload.to_string());
    row
}

/// An assignment's key as the board writes it for a card's one duty.
fn duty_key(card: &NodeId) -> String {
    let part = card
        .as_str()
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace('.', "%2E");
    format!("{part}.")
}

/// Rows the file's reader mapped with their content during one call.
async fn rows_one_call_costs(
    work: &WorkGraph,
    settings: &SettingsDb,
    ending: &str,
) -> (u64, EndedMarks) {
    let before = work.reader_payload_row_count().expect("the file's counter");
    let marks = mark(work, settings, all_free, ending).await;
    let rows = work.reader_payload_row_count().expect("the file's counter") - before;
    (rows, marks)
}

/// One call reads every duty row on the board once, plus a fixed few rows for
/// each card it marks: its card and its duties again as the write anchors them.
/// With 297 more duties of other names on the board, one call marking two cards
/// reads about 297 more rows, not a multiple of it.
#[tokio::test]
async fn ended_holder_one_call_reads_each_duty_row_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let first = card_in(&work, "first", "ready").await;
    let second = card_in(&work, "second", "ready").await;
    assign(&work, &first, None, "orch", GONE).await;
    assign(&work, &second, None, "orch", GONE).await;
    let mut few = Vec::new();
    for key in ["other-one", "other-two", "other-three"] {
        let other = card_in(&work, key, "ready").await;
        few.push(assign(&work, &other, None, "orch", "b-an3").await);
    }
    // A first call settles anything a first read does once.
    mark(&work, &settings, all_free, "end-0").await;

    let (rows_few, marks_few) = rows_one_call_costs(&work, &settings, "end-1").await;
    assert_eq!(marks_few.cards.len(), 2, "control: {marks_few:?}");
    assert!(
        rows_few >= 5,
        "control: the counter saw the read of five duties: {rows_few}"
    );

    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let card_row = work
        .storage()
        .get_node(&scope, &few[0].record.card)
        .await
        .expect("template card");
    let assignment_row = work
        .storage()
        .get_node(&scope, &few[0].id)
        .await
        .expect("template duty");
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin");
    let mut rows = Vec::with_capacity(2 * ADDED_DUTIES);
    for index in 0..ADDED_DUTIES {
        let card = cloned(
            &card_row,
            &artifact,
            "card",
            &format!("bulk-{index:06}"),
            2 * index + 1,
            at,
            |_| {},
        );
        let card_id = card.core.id.clone();
        rows.push(card);
        rows.push(cloned(
            &assignment_row,
            &artifact,
            "assignment",
            &duty_key(&card_id),
            2 * index + 2,
            at,
            |payload| payload["assignment"]["card"] = serde_json::json!(card_id.as_str()),
        ));
    }
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: rows,
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("board fixture");
    assert_eq!(
        work.assignments().await.expect("every duty").len(),
        ADDED_DUTIES + 2 + few.len(),
        "control: the board holds 300 other duties"
    );

    let (rows_many, marks_many) = rows_one_call_costs(&work, &settings, "end-2").await;
    assert_eq!(marks_many.cards.len(), 2, "control: {marks_many:?}");
    let grown = rows_many - rows_few;
    assert!(
        grown >= ADDED_DUTIES as u64,
        "every duty row is read: {rows_few} rows with 3 other duties, {rows_many} with 300"
    );
    assert!(
        grown < 2 * ADDED_DUTIES as u64,
        "each duty row is read once, not once per card: {rows_few} rows with 3 other \
         duties, {rows_many} with 300"
    );
}

/// The duties a card read returns now, as agents see them.
async fn card_read(work: &WorkGraph, card: &WorkNode) -> Vec<hylla_work::CardDuty> {
    let at = work.high_water().await.expect("pin");
    work.card_duties_at(&card.id, at, &agents(), &BoardNames::default())
        .await
        .expect("duties")
        .duties
}

/// The card read returns the mark with the duty.
#[tokio::test]
async fn ended_holder_the_card_read_carries_the_mark() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let on = card_in(&work, "on", "ready").await;
    assign(&work, &on, None, "orch", GONE).await;
    let before = card_read(&work, &on).await;
    assert_eq!(before.len(), 1, "control: {before:?}");
    assert_eq!(before[0].holder_ended, None, "control");

    mark(&work, &settings, all_free, "end-1").await;
    let after = card_read(&work, &on).await;
    assert_eq!(after.len(), 1, "{after:?}");
    let stored = mark_on(&work, &on, None).await;
    assert!(stored.is_some(), "control");
    assert_eq!(after[0].holder_ended, stored);
}

/// The person holds no session and is always there to be told: a queue held by
/// the developer is not orphaned, whatever the locks say.
#[tokio::test]
async fn ended_holder_a_queue_held_by_the_developer_is_not_orphaned() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let settings = settings().await;
    let on = card_in(&work, "on", "ready").await;
    assign(&work, &on, None, "orch", GONE).await;
    let mut his = queue();
    his.holds_by = hylla_settings::HoldsBy::one(DEVELOPER);

    let marks = mark_with(
        &work,
        &settings,
        all_free,
        "end-1",
        Some(&his),
        true,
        WRITER,
    )
    .await
    .expect("marked");
    assert_eq!(marks.cards.len(), 1, "{marks:?}");
    assert_eq!(marks.cards[0].told, [DEVELOPER]);
    assert!(!marks.cards[0].orphaned, "{marks:?}");
    let mark = mark_on(&work, &on, None).await.expect("marked");
    assert!(!mark.orphaned, "{mark:?}");
    assert!(
        notices(&work, &on).await[0]
            .body
            .ends_with("Reassign it or finish it.")
    );
}
