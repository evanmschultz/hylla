//! An ended agent's record is ended, then its unfinished duties are marked and each card holding
//! one is told. Real SQLite for the settings and the work graph; the lock read is a stand-in, so
//! no process is started.

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_config::{
    Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML, resolve_data_dirs,
};
use hylla_runtime::agent_end::{
    AgentEndError, AgentEnded, BoardStepError, EndPolicy, RecordEnd, agent_has_ended,
};
use hylla_settings::{
    AgentState, AgentTypeDeclaration, AgentTypeFreshOrKept, BOARD_QUEUE_KEY, BoardNames,
    BoardQueue, NewAgentRecord, QueueStateMeans, SettingsDb, SettingsError, ShortId, WhenCutOff,
    shipped_board_queue, shipped_board_settled,
};
use hylla_work::queue_holder::{HolderObservation, HolderUnknown};
use hylla_work::{
    Assignment, AssignmentSet, Author, BoardColumns, DEVELOPER, DeclaredColumns, EndedMarks,
    HolderEnded, NewCard, QueueRules, Reader, Sight, WorkEdgeKind, WorkGraph, WorkLimits, WorkNode,
    WorkNodeKind,
};
use pretty_assertions::assert_eq;
use time::OffsetDateTime;

/// The ended agent's board name.
const GONE: &str = "b-gone";

/// The name the marks and notices are written as.
const WRITER: &str = "queue";

/// The board's columns, declared in settings and on each card write.
const COLUMNS: [&str; 2] = ["ready", "running"];

fn cascade(base: &str) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade.push(Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        base.to_owned(),
    ))));
    cascade
}

/// The work graph under `dir`, and settings holding the board's columns and its queue.
async fn board(dir: &tempfile::TempDir) -> (WorkGraph, SettingsDb, WorkLimits) {
    let base = dir.path().to_str().expect("utf8").to_owned();
    let cascade = cascade(&base);
    let dirs = resolve_data_dirs(&cascade, None).expect("data dirs");
    let work = WorkGraph::open(&dirs, &cascade).await.expect("open work");
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    for (at, column) in (1000..).step_by(10).zip(COLUMNS) {
        settings
            .vocab_column_declare(column, at)
            .await
            .expect("column");
    }
    settings
        .setting_set(
            BOARD_QUEUE_KEY,
            &serde_json::to_value(queue()).expect("queue json"),
        )
        .await
        .expect("queue stored");
    assert_eq!(
        settings.board_queue().await.expect("queue read"),
        Some(queue()),
        "control: the stored queue reads back"
    );
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    (work, settings, limits)
}

/// The shipped queue, held by `orch`, declaring no event, so a write lands the row alone.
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

/// Everyone a test assigns to.
fn known() -> Vec<String> {
    [GONE, "b-an1"].into_iter().map(str::to_owned).collect()
}

async fn card_in(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("orch").expect("author"),
            title: format!("Title of {key}"),
            column: "ready".to_owned(),
            body: format!("Body of {key}"),
            to: Vec::new(),
        },
        &DeclaredColumns::new(COLUMNS).expect("columns"),
    )
    .await
    .expect("card")
}

/// A first write of the card's one duty, waiting, done by `assignee`.
async fn assign(
    work: &WorkGraph,
    limits: &WorkLimits,
    card: &WorkNode,
    assignee: &str,
) -> Assignment {
    let (declared, sight, names) = (
        queue(),
        Sight::new(Reader::Agent, BTreeSet::new()),
        BoardNames::default(),
    );
    let columns = BoardColumns::new(COLUMNS, &BTreeSet::new());
    let settled = shipped_board_settled().expect("the seed");
    work.assignment_set(
        AssignmentSet {
            card: card.id.clone(),
            duty: None,
            owner: Some("orch".to_owned()),
            assignee: Some(assignee.to_owned()),
            rank: Some(1),
            state: state(QueueStateMeans::Waiting),
            blocked_by: Vec::new(),
            scope: "the scope".to_owned(),
            author: Author::new("orch").expect("author"),
        },
        None,
        QueueRules {
            queue: &declared,
            sight: &sight,
            names: &names,
            columns: &columns,
            settled: &settled,
        },
        &known(),
        limits,
    )
    .await
    .expect("assigned")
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

/// The mark the ended agent left on the card's one duty.
async fn mark_on(work: &WorkGraph, card: &WorkNode) -> Option<HolderEnded> {
    work.assignment(&card.id, None)
        .await
        .expect("read")
        .expect("there")
        .record
        .holder_ended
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

/// A lock read that cannot answer.
fn unknown(_: &[String]) -> HolderObservation {
    HolderObservation::Unknown(HolderUnknown::Missing)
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

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

/// Saves an agent named [`GONE`] under `short_id`; it starts out starting.
async fn started(db: &SettingsDb, short_id: &str) -> ShortId {
    let type_id = with_type(db).await;
    let agent = NewAgentRecord {
        short_id: ShortId::parse(short_id).expect("a short id"),
        name: GONE.to_owned(),
        type_id,
        terminal: Some(format!("term-{short_id}")),
        start_folder: format!("/agents/{short_id}").into(),
        hylla_made_start_folder: true,
        working_folder: None,
        started_at: OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("a time"),
        host: None,
    };
    db.agent_record_save(&agent).await.expect("saved");
    agent.short_id
}

/// Saves the agent and marks it living.
async fn living(db: &SettingsDb, short_id: &str) -> ShortId {
    let id = started(db, short_id).await;
    db.agent_record_mark_living(&id).await.expect("living");
    id
}

/// One call as [`WRITER`], the developer told only when the queue's holder is not.
async fn end<L>(
    settings: &SettingsDb,
    work: &WorkGraph,
    id: &ShortId,
    lock: L,
    when: SystemTime,
) -> Result<AgentEnded, AgentEndError>
where
    L: Fn(&[String]) -> HolderObservation,
{
    let writer = Author::new(WRITER).expect("writer");
    agent_has_ended(
        settings,
        work,
        id,
        lock,
        when,
        EndPolicy {
            writer: &writer,
            also_developer: false,
        },
    )
    .await
}

/// What the board step marked, which must have passed.
fn marks(ended: &AgentEnded) -> &EndedMarks {
    ended.marks.as_ref().expect("the board step passed")
}

/// Whether anyone holds the ended name, the locks all free.
async fn gone_held(settings: &SettingsDb) -> Vec<String> {
    hylla_work::names_held(settings, &[GONE.to_owned()], all_free)
        .await
        .expect("names held")
}

/// A living agent with duties on two cards: its record is ended at the given time and frees its
/// name, each card gets one notice, and each duty carries a mark for this ending.
#[tokio::test]
async fn agent_end_a_living_agent_is_ended_and_its_duties_marked() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings, limits) = board(&dir).await;
    let first = card_in(&work, "first").await;
    let second = card_in(&work, "second").await;
    let other = card_in(&work, "other").await;
    assign(&work, &limits, &first, GONE).await;
    assign(&work, &limits, &second, GONE).await;
    assign(&work, &limits, &other, "b-an1").await;
    let id = living(&settings, "aaaaaa").await;
    assert_eq!(
        gone_held(&settings).await,
        [GONE],
        "control: the living agent holds its name"
    );

    let when = at(1_800_000_100);
    let ended = end(&settings, &work, &id, all_free, when)
        .await
        .expect("ended");
    assert_eq!(ended.record_end, RecordEnd::EndedNow);
    assert_eq!(ended.record.state, AgentState::Ended);
    assert_eq!(ended.record.ended_at, Some(OffsetDateTime::from(when)));
    assert!(!ended.record.holds_name, "{:?}", ended.record);
    let stored = settings
        .agent_record_get(&id)
        .await
        .expect("get")
        .expect("there");
    assert_eq!(stored, ended.record);
    assert!(gone_held(&settings).await.is_empty(), "the name is free");

    assert!(!marks(&ended).held_again, "{:?}", ended.marks);
    assert_eq!(marks(&ended).cards.len(), 2, "{:?}", ended.marks);
    for card in [&first, &second] {
        let told = notices(&work, card).await;
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0].to, [DEVELOPER], "nobody holds the queue");
        let mark = mark_on(&work, card).await.expect("marked");
        assert_eq!(mark.name, GONE);
        assert_eq!(mark.ending, id.as_str());
    }
    assert_eq!(
        mark_on(&work, &other).await,
        None,
        "control: another name's"
    );
    assert!(notices(&work, &other).await.is_empty(), "control");
}

/// A second call, later, finds the record ended: it keeps the first end time, marks nothing and
/// writes no second notice.
#[tokio::test]
async fn agent_end_a_second_call_repeats_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings, limits) = board(&dir).await;
    let first = card_in(&work, "first").await;
    let second = card_in(&work, "second").await;
    assign(&work, &limits, &first, GONE).await;
    assign(&work, &limits, &second, GONE).await;
    let id = living(&settings, "aaaaaa").await;

    let when = at(1_800_000_100);
    let once = end(&settings, &work, &id, all_free, when)
        .await
        .expect("first call");
    assert_eq!(marks(&once).cards.len(), 2, "control: {:?}", once.marks);
    assert_eq!(every_notice(&work).await.len(), 2, "control");
    let marks_before = [mark_on(&work, &first).await, mark_on(&work, &second).await];

    let again = end(&settings, &work, &id, all_free, at(1_800_000_900))
        .await
        .expect("second call");
    assert_eq!(again.record_end, RecordEnd::WasEnded);
    assert!(!marks(&again).held_again, "{:?}", again.marks);
    assert!(marks(&again).cards.is_empty(), "{:?}", again.marks);
    assert_eq!(every_notice(&work).await.len(), 2);
    assert_eq!(
        [mark_on(&work, &first).await, mark_on(&work, &second).await,],
        marks_before
    );
    assert_eq!(again.record.ended_at, Some(OffsetDateTime::from(when)));
    assert_eq!(
        settings
            .agent_record_get(&id)
            .await
            .expect("get")
            .expect("there")
            .ended_at,
        Some(OffsetDateTime::from(when)),
        "the first end time is kept"
    );
}

/// A call that stopped after ending the record: the next call marks the duties and writes the
/// notices.
#[tokio::test]
async fn agent_end_a_record_ended_before_still_has_its_duties_marked() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings, limits) = board(&dir).await;
    let on = card_in(&work, "on").await;
    assign(&work, &limits, &on, GONE).await;
    let id = living(&settings, "aaaaaa").await;
    let first_end = at(1_800_000_100);
    settings
        .agent_record_mark_ended(&id, OffsetDateTime::from(first_end))
        .await
        .expect("only the record step");
    assert_eq!(mark_on(&work, &on).await, None, "control: not marked yet");
    assert!(every_notice(&work).await.is_empty(), "control");

    let ended = end(&settings, &work, &id, all_free, at(1_800_000_500))
        .await
        .expect("ended");
    assert_eq!(ended.record_end, RecordEnd::WasEnded);
    assert_eq!(ended.record.ended_at, Some(OffsetDateTime::from(first_end)));
    assert_eq!(marks(&ended).cards.len(), 1, "{:?}", ended.marks);
    assert_eq!(
        mark_on(&work, &on).await.expect("marked").ending,
        id.as_str()
    );
    assert_eq!(notices(&work, &on).await.len(), 1);
}

/// A starting agent is refused: its record stays starting, and nothing is marked or told.
#[tokio::test]
async fn agent_end_a_starting_agent_is_refused_and_nothing_is_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings, limits) = board(&dir).await;
    let on = card_in(&work, "on").await;
    assign(&work, &limits, &on, GONE).await;
    let id = started(&settings, "aaaaaa").await;

    let refused = end(&settings, &work, &id, all_free, at(1_800_000_100))
        .await
        .expect_err("a starting agent is not ended");
    assert!(
        matches!(
            &refused,
            AgentEndError::Record(SettingsError::AgentStateRefused {
                found: AgentState::Starting,
                ..
            })
        ),
        "{refused:?}"
    );
    let stored = settings
        .agent_record_get(&id)
        .await
        .expect("get")
        .expect("there");
    assert_eq!(stored.state, AgentState::Starting);
    assert_eq!(stored.ended_at, None);
    // A starting record holds its name, so the board step would mark nothing either way: the
    // error and the stored state above are the proof that step 1 stopped the call.
    assert_eq!(gone_held(&settings).await, [GONE], "the name is still held");
    assert_eq!(mark_on(&work, &on).await, None);
    assert!(every_notice(&work).await.is_empty());

    settings
        .agent_record_mark_living(&id)
        .await
        .expect("living");
    let ended = end(&settings, &work, &id, all_free, at(1_800_000_200))
        .await
        .expect("control: a living agent ends");
    assert_eq!(marks(&ended).cards.len(), 1, "control: {:?}", ended.marks);
}

/// An unknown short id is refused, and nothing is written.
#[tokio::test]
async fn agent_end_an_unknown_short_id_is_refused_and_nothing_is_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings, limits) = board(&dir).await;
    let on = card_in(&work, "on").await;
    assign(&work, &limits, &on, GONE).await;
    let known_id = living(&settings, "aaaaaa").await;
    let unknown_id = ShortId::parse("zzzzzz").expect("a short id");

    let refused = end(&settings, &work, &unknown_id, all_free, at(1_800_000_100))
        .await
        .expect_err("an unknown short id");
    assert!(
        matches!(
            &refused,
            AgentEndError::Record(SettingsError::AgentRecordNotFound { short_id })
                if short_id == "zzzzzz"
        ),
        "{refused:?}"
    );
    assert_eq!(
        settings
            .agent_record_get(&known_id)
            .await
            .expect("get")
            .expect("there")
            .state,
        AgentState::Living,
        "the other agent is untouched"
    );
    assert_eq!(mark_on(&work, &on).await, None);
    assert!(every_notice(&work).await.is_empty());

    let ended = end(&settings, &work, &known_id, all_free, at(1_800_000_200))
        .await
        .expect("control: a known id ends");
    assert_eq!(marks(&ended).cards.len(), 1, "control: {:?}", ended.marks);
}

/// A lock read that cannot answer holds the name: the record is ended and nothing is marked. A
/// second call with a free lock marks the duties and writes the notices.
#[tokio::test]
async fn agent_end_a_name_still_held_marks_nothing_until_called_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings, limits) = board(&dir).await;
    let first = card_in(&work, "first").await;
    let second = card_in(&work, "second").await;
    assign(&work, &limits, &first, GONE).await;
    assign(&work, &limits, &second, GONE).await;
    let id = living(&settings, "aaaaaa").await;

    let when = at(1_800_000_100);
    let held = end(&settings, &work, &id, unknown, when)
        .await
        .expect("record ended");
    assert_eq!(held.record_end, RecordEnd::EndedNow);
    assert_eq!(held.record.state, AgentState::Ended);
    assert!(marks(&held).held_again, "{:?}", held.marks);
    assert!(marks(&held).cards.is_empty(), "{:?}", held.marks);
    assert_eq!(mark_on(&work, &first).await, None);
    assert_eq!(mark_on(&work, &second).await, None);
    assert!(every_notice(&work).await.is_empty());

    let again = end(&settings, &work, &id, all_free, at(1_800_000_300))
        .await
        .expect("second call");
    assert_eq!(again.record_end, RecordEnd::WasEnded);
    assert!(!marks(&again).held_again, "control: {:?}", again.marks);
    assert_eq!(marks(&again).cards.len(), 2, "{:?}", again.marks);
    assert_eq!(again.record.ended_at, Some(OffsetDateTime::from(when)));
    for card in [&first, &second] {
        assert_eq!(
            mark_on(&work, card).await.expect("marked").ending,
            id.as_str()
        );
        assert_eq!(notices(&work, card).await.len(), 1);
    }
}

/// The policy's writer writes the notice, and the developer is told beside the queue's holder
/// only when the policy says so.
#[tokio::test]
async fn agent_end_the_policy_names_the_writer_and_who_is_told() {
    for (also_developer, told) in [(true, vec!["orch", DEVELOPER]), (false, vec!["orch"])] {
        let dir = tempfile::tempdir().expect("tempdir");
        let (work, settings, limits) = board(&dir).await;
        let on = card_in(&work, "on").await;
        assign(&work, &limits, &on, GONE).await;
        let id = living(&settings, "aaaaaa").await;
        let writer = Author::new("b-writer").expect("writer");

        let ended = agent_has_ended(
            &settings,
            &work,
            &id,
            orch_held,
            at(1_800_000_100),
            EndPolicy {
                writer: &writer,
                also_developer,
            },
        )
        .await
        .expect("ended");
        assert_eq!(marks(&ended).cards.len(), 1, "{:?}", ended.marks);
        assert!(
            !marks(&ended).cards[0].orphaned,
            "the queue's holder is held"
        );
        let line = notices(&work, &on).await;
        assert_eq!(line.len(), 1, "{line:?}");
        assert_eq!(line[0].to, told, "also_developer: {also_developer}");
        assert_eq!(line[0].author.as_str(), "b-writer");
        assert_eq!(mark_on(&work, &on).await.expect("marked").told, told);
    }
}

/// A call after some cards were marked marks only the rest, and writes no second notice on a
/// card already told.
#[tokio::test]
async fn agent_end_a_call_after_some_cards_were_marked_marks_only_the_rest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings, limits) = board(&dir).await;
    let done = card_in(&work, "done").await;
    let left = card_in(&work, "left").await;
    assign(&work, &limits, &done, GONE).await;
    let id = living(&settings, "aaaaaa").await;
    let once = end(&settings, &work, &id, all_free, at(1_800_000_100))
        .await
        .expect("first call");
    assert_eq!(marks(&once).cards.len(), 1, "control: {:?}", once.marks);
    let done_mark = mark_on(&work, &done).await;
    assert!(done_mark.is_some(), "control: the first card is marked");

    assign(&work, &limits, &left, GONE).await;
    assert_eq!(mark_on(&work, &left).await, None, "control: not marked yet");

    let again = end(&settings, &work, &id, all_free, at(1_800_000_900))
        .await
        .expect("second call");
    assert_eq!(again.record_end, RecordEnd::WasEnded);
    assert_eq!(marks(&again).cards.len(), 1, "{:?}", again.marks);
    assert_eq!(marks(&again).cards[0].card, left.id);
    assert_eq!(
        mark_on(&work, &left).await.expect("marked").ending,
        id.as_str()
    );
    assert_eq!(
        mark_on(&work, &done).await,
        done_mark,
        "the first mark is kept"
    );
    assert_eq!(notices(&work, &done).await.len(), 1);
    assert_eq!(notices(&work, &left).await.len(), 1);
}

/// A queue row that does not read stops the board step after the record is ended: the call
/// answers `Ok`, the record is ended at its end time, the marks name the queue read, and no
/// duty is marked. Once the row is mended, the next call marks each duty and tells each card
/// once, and keeps the first end time; a third call writes nothing more. Fails when a board
/// failure comes back as the outer `Err`, when the later call writes the record again, or when
/// a mark or a notice is written twice.
#[tokio::test]
async fn agent_end_a_queue_that_does_not_read_fails_only_the_board_step() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings, limits) = board(&dir).await;
    let first = card_in(&work, "first").await;
    let second = card_in(&work, "second").await;
    assign(&work, &limits, &first, GONE).await;
    assign(&work, &limits, &second, GONE).await;
    let id = living(&settings, "aaaaaa").await;
    settings
        .setting_set(BOARD_QUEUE_KEY, &serde_json::json!("not a queue"))
        .await
        .expect("a bad row stored");
    assert!(
        settings.board_queue().await.is_err(),
        "control: the stored queue does not read"
    );

    let when = at(1_800_000_100);
    let failed = end(&settings, &work, &id, all_free, when)
        .await
        .expect("the record step passed");
    assert_eq!(failed.record_end, RecordEnd::EndedNow);
    assert_eq!(failed.record.state, AgentState::Ended);
    assert_eq!(failed.record.ended_at, Some(OffsetDateTime::from(when)));
    assert!(
        matches!(
            &failed.marks,
            Err(BoardStepError::Queue(SettingsError::CorruptRow(_)))
        ),
        "{:?}",
        failed.marks
    );
    assert_eq!(
        settings
            .agent_record_get(&id)
            .await
            .expect("get")
            .expect("there")
            .ended_at,
        Some(OffsetDateTime::from(when)),
        "the record is ended"
    );
    assert_eq!(mark_on(&work, &first).await, None);
    assert_eq!(mark_on(&work, &second).await, None);
    assert!(every_notice(&work).await.is_empty());

    settings
        .setting_set(
            BOARD_QUEUE_KEY,
            &serde_json::to_value(queue()).expect("queue json"),
        )
        .await
        .expect("the row mended");
    let again = end(&settings, &work, &id, all_free, at(1_800_000_900))
        .await
        .expect("second call");
    assert_eq!(again.record_end, RecordEnd::WasEnded);
    assert!(!marks(&again).held_again, "{:?}", again.marks);
    assert_eq!(marks(&again).cards.len(), 2, "{:?}", again.marks);
    assert_eq!(again.record.ended_at, Some(OffsetDateTime::from(when)));
    assert_eq!(
        settings
            .agent_record_get(&id)
            .await
            .expect("get")
            .expect("there")
            .ended_at,
        Some(OffsetDateTime::from(when)),
        "the first end time is kept"
    );
    for card in [&first, &second] {
        assert_eq!(
            mark_on(&work, card).await.expect("marked").ending,
            id.as_str()
        );
        assert_eq!(notices(&work, card).await.len(), 1);
    }
    assert_eq!(every_notice(&work).await.len(), 2);

    let third = end(&settings, &work, &id, all_free, at(1_800_001_000))
        .await
        .expect("third call");
    assert!(marks(&third).cards.is_empty(), "{:?}", third.marks);
    assert_eq!(every_notice(&work).await.len(), 2, "no second notice");
}

/// A record refusal answers the outer `Err` before the board step runs, even when the board
/// step would fail too: the starting record stays as it was, and nothing is marked or told.
/// Fails when the board step runs before the record step, or when a refusal comes back inside
/// `Ok`.
#[tokio::test]
async fn agent_end_a_record_refusal_is_the_outer_err_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (work, settings, limits) = board(&dir).await;
    let on = card_in(&work, "on").await;
    assign(&work, &limits, &on, GONE).await;
    let id = started(&settings, "aaaaaa").await;
    settings
        .setting_set(BOARD_QUEUE_KEY, &serde_json::json!("not a queue"))
        .await
        .expect("a bad row stored");

    let refused = end(&settings, &work, &id, all_free, at(1_800_000_100))
        .await
        .expect_err("a starting agent is not ended");
    assert!(
        matches!(
            &refused,
            AgentEndError::Record(SettingsError::AgentStateRefused {
                found: AgentState::Starting,
                ..
            })
        ),
        "{refused:?}"
    );
    let stored = settings
        .agent_record_get(&id)
        .await
        .expect("get")
        .expect("there");
    assert_eq!(stored.state, AgentState::Starting);
    assert_eq!(stored.ended_at, None);
    assert_eq!(mark_on(&work, &on).await, None);
    assert!(every_notice(&work).await.is_empty());
}
