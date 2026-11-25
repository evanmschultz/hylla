//! A card read returns the card's duties, read from today's assignment rows:
//! for each, who answers for it, who holds it, its state and what it waits on.
//! A reader who may not see the card gets no duty and no count; a blocker the
//! reader may not be told of is counted, never named. The read costs the card's
//! own duties, whatever else the board holds.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_settings::{
    BoardAliases, BoardNames, BoardQueue, BoardSettled, QueueStateMeans, shipped_board_queue,
    shipped_board_settled,
};
use hylla_work::{
    Assignment, AssignmentSet, Author, BoardColumns, CardDuties, CardDuty, DeclaredColumns,
    NewCard, NewQuestion, QueueRules, Reader, Sight, WorkGraph, WorkLimits, WorkNode,
};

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

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

/// The shipped queue declaring no event, so a write lands the row alone.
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

/// An agent that sees every column: the rows are written as if `vault` were public.
fn writer_sight() -> Sight {
    Sight::new(Reader::Agent, BTreeSet::new())
}

/// An agent for whom `vault` is the person's alone.
fn agent() -> Sight {
    Sight::new(Reader::Agent, BTreeSet::from(["vault".to_owned()]))
}

async fn card_in(work: &WorkGraph, key: &str, column: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("orchestrator").expect("author"),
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

async fn assign(
    work: &WorkGraph,
    card: &WorkNode,
    duty: Option<&str>,
    assignee: &str,
    blocked_by: Vec<NodeId>,
) -> Assignment {
    let (declared, sight, names) = (queue(), writer_sight(), BoardNames::default());
    work.assignment_set(
        AssignmentSet {
            card: card.id.clone(),
            duty: duty.map(str::to_owned),
            owner: Some("orch".to_owned()),
            assignee: Some(assignee.to_owned()),
            rank: Some(1),
            state: state(QueueStateMeans::Waiting),
            blocked_by,
            scope: "the scope".to_owned(),
            author: Author::new("orch").expect("author"),
        },
        None,
        QueueRules {
            queue: &declared,
            sight: &sight,
            names: &names,
            columns: &BOARD_COLUMNS,
            settled: &SETTLED,
        },
        &[assignee.to_owned()],
        &limits(),
    )
    .await
    .expect("assigned")
}

async fn duties(work: &WorkGraph, card: &WorkNode, sight: &Sight) -> Vec<CardDuty> {
    let at = work.high_water().await.expect("pin");
    let read = work
        .card_duties_at(&card.id, at, sight, &BoardNames::default())
        .await
        .expect("duties");
    assert_eq!(read.unreadable, 0, "every row reads");
    read.duties
}

/// Set a duty, read the card, see the duty: who answers for it, who holds it,
/// its state and what it waits on. A report of the duty changes what the read
/// returns. A card with no duty returns none.
#[tokio::test]
async fn card_duties_a_card_read_returns_its_duties() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card_in(&work, "on", "ready").await;
    let blocker = card_in(&work, "first", "ready").await;
    assert_eq!(
        duties(&work, &on, &agent()).await,
        Vec::<CardDuty>::new(),
        "no duty yet"
    );

    assign(&work, &on, None, "b-an1", vec![blocker.id.clone()]).await;
    let row = assign(&work, &on, Some("check"), "b-an2", Vec::new()).await;
    assert_eq!(
        duties(&work, &on, &agent()).await,
        [
            CardDuty {
                duty: None,
                owner: Some("orch".to_owned()),
                assignee: Some("b-an1".to_owned()),
                state: state(QueueStateMeans::Waiting),
                blocked_by: vec![blocker.id.clone()],
                blocked_out_of_sight: 0,
                holder_ended: None,
            },
            CardDuty {
                duty: Some("check".to_owned()),
                owner: Some("orch".to_owned()),
                assignee: Some("b-an2".to_owned()),
                state: state(QueueStateMeans::Waiting),
                blocked_by: Vec::new(),
                blocked_out_of_sight: 0,
                holder_ended: None,
            },
        ]
    );
    assert_eq!(
        duties(&work, &blocker, &agent()).await,
        Vec::<CardDuty>::new(),
        "only its own card's"
    );

    let (declared, sight, names) = (queue(), writer_sight(), BoardNames::default());
    work.assignment_report(
        "b-an2",
        &row.id,
        row.version,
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
    assert_eq!(
        duties(&work, &on, &agent()).await[1].state,
        state(QueueStateMeans::Active),
        "the report shows"
    );
}

/// A duty on a card the reader may not see is neither returned nor counted.
/// A blocker the reader may not be told of is counted and not named.
#[tokio::test]
async fn card_duties_a_hidden_card_returns_none_and_a_hidden_blocker_is_only_counted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let hidden = card_in(&work, "hidden", "vault").await;
    assign(&work, &hidden, None, "b-an1", Vec::new()).await;
    assert_eq!(
        duties(&work, &hidden, &writer_sight()).await.len(),
        1,
        "control: one who sees the column sees the duty"
    );
    assert_eq!(
        duties(&work, &hidden, &agent()).await,
        Vec::<CardDuty>::new(),
        "no duty, no count"
    );

    let open_card = card_in(&work, "open", "ready").await;
    assign(&work, &open_card, None, "b-an2", vec![hidden.id.clone()]).await;
    let shown = duties(&work, &open_card, &agent()).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].blocked_by, Vec::<NodeId>::new(), "not named");
    assert_eq!(shown[0].blocked_out_of_sight, 1, "counted");
    let seen = duties(&work, &open_card, &writer_sight()).await;
    assert_eq!(
        seen[0].blocked_by,
        std::slice::from_ref(&hidden.id),
        "control"
    );
    assert_eq!(seen[0].blocked_out_of_sight, 0, "control");
}

/// The read is at the pin it is given: a duty set after it is not returned.
#[tokio::test]
async fn card_duties_a_card_read_returns_the_duties_at_its_pin() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card_in(&work, "on", "ready").await;
    assign(&work, &on, None, "b-an1", Vec::new()).await;
    let at = work.high_water().await.expect("pin");
    assign(&work, &on, Some("later"), "b-an2", Vec::new()).await;
    let read = work
        .card_duties_at(&on.id, at, &agent(), &BoardNames::default())
        .await
        .expect("duties")
        .duties;
    assert_eq!(read.len(), 1, "{read:?}");
    assert_eq!(read[0].duty, None);
    assert_eq!(
        duties(&work, &on, &agent()).await.len(),
        2,
        "control: the read now sees both"
    );
}

/// Other cards' duties, each on a card of its own, added to the board at once.
const MANY_OTHER_DUTIES: usize = 300;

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

/// Rows the file's reader mapped with their content during one duty read of
/// `card` at the latest write, after one read to settle anything a first read
/// does once.
async fn rows_one_read_costs(work: &WorkGraph, card: &WorkNode) -> (u64, Vec<CardDuty>) {
    duties(work, card, &agent()).await;
    let at = work.high_water().await.expect("pin");
    let before = work.reader_payload_row_count().expect("the file's counter");
    let read = work
        .card_duties_at(&card.id, at, &agent(), &BoardNames::default())
        .await
        .expect("duties");
    let rows = work.reader_payload_row_count().expect("the file's counter") - before;
    (rows, read.duties)
}

/// The duty read of one card costs the same rows when the board holds a few
/// other duties and when it holds many: it reads the card's own and what they
/// name, never every duty on the board. A read of every duty is the control:
/// it shows the counter sees each added row.
#[tokio::test]
async fn card_duties_one_cards_read_costs_the_same_on_a_board_of_many_duties() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card_in(&work, "on", "ready").await;
    let blocker = card_in(&work, "first", "ready").await;
    assign(&work, &on, None, "b-an1", vec![blocker.id.clone()]).await;
    assign(&work, &on, Some("check"), "b-an2", Vec::new()).await;
    let mut few = Vec::new();
    for key in ["other-one", "other-two", "other-three"] {
        let other = card_in(&work, key, "ready").await;
        few.push(assign(&work, &other, None, "b-an3", Vec::new()).await);
    }

    let (rows_few, read_few) = rows_one_read_costs(&work, &on).await;
    assert_eq!(read_few.len(), 2, "control: it read the card's duties");
    assert!(
        rows_few >= 2,
        "control: the counter saw the read: {rows_few}"
    );

    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let card_row = work
        .storage()
        .get_node(&scope, &blocker.id)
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
    let mut rows = Vec::with_capacity(2 * MANY_OTHER_DUTIES);
    for index in 0..MANY_OTHER_DUTIES {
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
            scope: scope.clone(),
            nodes: rows,
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("board fixture");

    let before = work.reader_payload_row_count().expect("the file's counter");
    let every = work.assignments().await.expect("every duty");
    let every_rows = work.reader_payload_row_count().expect("the file's counter") - before;
    assert_eq!(every.len(), MANY_OTHER_DUTIES + 2 + few.len(), "control");
    assert!(
        every_rows >= MANY_OTHER_DUTIES as u64,
        "control: the counter sees a read of every duty: {every_rows}"
    );

    let (rows_many, read_many) = rows_one_read_costs(&work, &on).await;
    assert_eq!(read_many, read_few, "the same duties");
    assert_eq!(
        rows_many, rows_few,
        "the read grew with the board's other duties"
    );
}

/// A duty that waits on another duty is judged by that duty's card: named when
/// the reader sees the card, counted when not. A blocker no longer on the board
/// is counted.
#[tokio::test]
async fn card_duties_a_duty_blocker_is_judged_by_its_card_and_a_gone_one_is_counted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card_in(&work, "on", "ready").await;
    let seen = card_in(&work, "seen", "ready").await;
    let seen_duty = assign(&work, &seen, None, "b-an2", Vec::new()).await;
    let hidden = card_in(&work, "hidden", "vault").await;
    let hidden_duty = assign(&work, &hidden, None, "b-an3", Vec::new()).await;
    let gone = work.card_id_named("gone");
    assign(
        &work,
        &on,
        None,
        "b-an1",
        vec![seen_duty.id.clone(), hidden_duty.id.clone(), gone],
    )
    .await;

    let shown = duties(&work, &on, &agent()).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(
        shown[0].blocked_by,
        std::slice::from_ref(&seen_duty.id),
        "named"
    );
    assert_eq!(shown[0].blocked_out_of_sight, 2, "the private and the gone");

    let all = duties(&work, &on, &writer_sight()).await;
    assert_eq!(all[0].blocked_by.len(), 2, "control: {all:?}");
    assert!(all[0].blocked_by.contains(&seen_duty.id), "control");
    assert!(all[0].blocked_by.contains(&hidden_duty.id), "control");
    assert_eq!(all[0].blocked_out_of_sight, 1, "control: the gone one");
}

/// The owner and the assignee read by the name they mean now.
#[tokio::test]
async fn card_duties_names_read_by_their_current_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card_in(&work, "on", "ready").await;
    assign(&work, &on, None, "b-an1", Vec::new()).await;
    let names = BoardNames::new(
        BoardAliases {
            aliases: BTreeMap::from([
                ("orch".to_owned(), "lead".to_owned()),
                ("b-an1".to_owned(), "b-new".to_owned()),
            ]),
        },
        Vec::new(),
    );
    let at = work.high_water().await.expect("pin");
    let read = work
        .card_duties_at(&on.id, at, &agent(), &names)
        .await
        .expect("duties")
        .duties;
    assert_eq!(read.len(), 1, "{read:?}");
    assert_eq!(read[0].owner.as_deref(), Some("lead"));
    assert_eq!(read[0].assignee.as_deref(), Some("b-new"));
    let raw = duties(&work, &on, &agent()).await;
    assert_eq!(raw[0].owner.as_deref(), Some("orch"), "control");
}

/// A card whose key starts with another's reads only its own duties.
#[tokio::test]
async fn card_duties_a_card_whose_key_starts_with_anothers_reads_only_its_own() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card_in(&work, "on", "ready").await;
    let longer = card_in(&work, "on-x", "ready").await;
    assign(&work, &on, None, "b-an1", Vec::new()).await;
    assign(&work, &longer, None, "b-an2", Vec::new()).await;
    let short_read = duties(&work, &on, &agent()).await;
    assert_eq!(short_read.len(), 1, "{short_read:?}");
    assert_eq!(short_read[0].assignee.as_deref(), Some("b-an1"));
    let long_read = duties(&work, &longer, &agent()).await;
    assert_eq!(long_read.len(), 1, "{long_read:?}");
    assert_eq!(long_read[0].assignee.as_deref(), Some("b-an2"));
}

/// A duty row that cannot be read does not stop the card's read: it is left
/// out and counted for a reader who sees the card, beside the duties that do
/// read. A reader who may not see the card gets no duty and no count.
#[tokio::test]
async fn card_duties_a_broken_row_is_left_out_and_counted_and_a_hidden_card_counts_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let open_card = card_in(&work, "open", "ready").await;
    let template = assign(&work, &open_card, None, "b-an1", Vec::new()).await;
    let hidden = card_in(&work, "hidden", "vault").await;
    assign(&work, &hidden, None, "b-an2", Vec::new()).await;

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
        &format!("{}broken", duty_key(&hidden.id)),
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

    let at = work.high_water().await.expect("pin");
    let unseen = work
        .card_duties_at(&hidden.id, at, &agent(), &BoardNames::default())
        .await
        .expect("a hidden card reads as none");
    assert_eq!(unseen, CardDuties::default(), "no duty, no count");

    let seen = work
        .card_duties_at(&hidden.id, at, &writer_sight(), &BoardNames::default())
        .await
        .expect("the card's read does not fail on a broken row");
    assert_eq!(seen.unreadable, 1, "the broken row is counted");
    assert_eq!(seen.duties.len(), 1, "{seen:?}");
    assert_eq!(
        seen.duties[0].assignee.as_deref(),
        Some("b-an2"),
        "the duty that reads is returned"
    );
}

/// Rewrites `id`'s row, from the next write on, as content no build can read.
/// Returns the error a strict read of it gives.
async fn break_row(work: &WorkGraph, id: &NodeId) -> String {
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
    let mut row = work.storage().get_node(&scope, id).await.expect("row");
    let at =
        Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
            .expect("pin");
    row.core.content = Some("not a duty".to_owned());
    row.version = SnapshotWindow::open(at);
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("broken row");
    work.node(id)
        .await
        .expect_err("control: the row no longer reads")
        .to_string()
}

async fn read_all(work: &WorkGraph, card: &WorkNode, sight: &Sight) -> CardDuties {
    let at = work.high_water().await.expect("pin");
    work.card_duties_at(&card.id, at, sight, &BoardNames::default())
        .await
        .expect("a blocker that cannot be read does not stop the card's read")
}

/// Neither `blocker`'s id nor the error its row gives shows in `read`.
fn tells_nothing_of(read: &CardDuties, blocker: &NodeId, error: &str) {
    let shown = format!("{read:?}");
    assert!(!shown.contains(blocker.as_str()), "its id shows: {shown}");
    assert!(!shown.contains(error), "its error shows: {shown}");
    assert!(
        !shown.contains("not a well-formed"),
        "error text shows: {shown}"
    );
    assert!(!shown.contains("not a duty"), "its content shows: {shown}");
}

/// A duty on a card the reader sees waits on a duty of another seen card whose
/// row cannot be read. The card opens, its duty is returned, and the blocker is
/// counted out of sight, never named; before the row broke it was named.
#[tokio::test]
async fn card_duties_an_unreadable_blocker_on_a_seen_card_is_counted_out_of_sight() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card_in(&work, "on", "ready").await;
    let other = card_in(&work, "other", "ready").await;
    let blocker = assign(&work, &other, None, "b-an2", Vec::new()).await;
    assign(&work, &on, None, "b-an1", vec![blocker.id.clone()]).await;
    assert_eq!(
        duties(&work, &on, &agent()).await[0].blocked_by,
        std::slice::from_ref(&blocker.id),
        "control: named while it reads"
    );

    let error = break_row(&work, &blocker.id).await;
    let read = read_all(&work, &on, &agent()).await;
    assert_eq!(read.unreadable, 0, "the card's own rows all read");
    assert_eq!(read.duties.len(), 1, "{read:?}");
    assert_eq!(read.duties[0].assignee.as_deref(), Some("b-an1"));
    assert_eq!(read.duties[0].blocked_by, Vec::<NodeId>::new(), "not named");
    assert_eq!(read.duties[0].blocked_out_of_sight, 1, "counted");
    tells_nothing_of(&read, &blocker.id, &error);
}

/// The same with the unreadable blocker on a card the reader may not see.
#[tokio::test]
async fn card_duties_an_unreadable_blocker_on_a_hidden_card_is_counted_out_of_sight() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card_in(&work, "on", "ready").await;
    let hidden = card_in(&work, "hidden", "vault").await;
    let blocker = assign(&work, &hidden, None, "b-an2", Vec::new()).await;
    assign(&work, &on, None, "b-an1", vec![blocker.id.clone()]).await;

    let error = break_row(&work, &blocker.id).await;
    for sight in [agent(), writer_sight()] {
        let read = read_all(&work, &on, &sight).await;
        assert_eq!(read.unreadable, 0, "the card's own rows all read");
        assert_eq!(read.duties.len(), 1, "{read:?}");
        assert_eq!(read.duties[0].blocked_by, Vec::<NodeId>::new(), "not named");
        assert_eq!(read.duties[0].blocked_out_of_sight, 1, "counted");
        tells_nothing_of(&read, &blocker.id, &error);
        assert!(
            !format!("{read:?}").contains("hidden"),
            "the private card's key shows: {read:?}"
        );
    }
}

/// The unreadable blocker is another duty on the same card: the read opens,
/// that row is counted once as unreadable, as it is with nothing waiting on
/// it, and the duty waiting on it counts it out of sight.
#[tokio::test]
async fn card_duties_an_unreadable_blocker_on_the_same_card_keeps_its_unreadable_count() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card_in(&work, "on", "ready").await;
    let first = assign(&work, &on, Some("first"), "b-an2", Vec::new()).await;
    assign(&work, &on, None, "b-an1", vec![first.id.clone()]).await;
    let control = card_in(&work, "control", "ready").await;
    let lone = assign(&work, &control, Some("first"), "b-an3", Vec::new()).await;
    assign(&work, &control, None, "b-an1", Vec::new()).await;

    let error = break_row(&work, &first.id).await;
    break_row(&work, &lone.id).await;
    let read = read_all(&work, &on, &agent()).await;
    let alone = read_all(&work, &control, &agent()).await;
    assert_eq!(
        alone.unreadable, 1,
        "control: nothing waits on its broken row"
    );
    assert_eq!(read.unreadable, alone.unreadable, "the same count");
    assert_eq!(read.duties.len(), 1, "{read:?}");
    assert_eq!(read.duties[0].duty, None);
    assert_eq!(read.duties[0].blocked_by, Vec::<NodeId>::new(), "not named");
    assert_eq!(read.duties[0].blocked_out_of_sight, 1, "counted");
    tells_nothing_of(&read, &first.id, &error);
}

/// Control: a blocker whose row reads is still named on a seen card, beside a
/// blocker on the same card whose row cannot be read.
#[tokio::test]
async fn card_duties_a_readable_blocker_beside_an_unreadable_one_is_still_named() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open(&dir).await;
    let on = card_in(&work, "on", "ready").await;
    let other = card_in(&work, "other", "ready").await;
    let readable = assign(&work, &other, None, "b-an2", Vec::new()).await;
    let broken = assign(&work, &other, Some("check"), "b-an3", Vec::new()).await;
    assign(
        &work,
        &on,
        None,
        "b-an1",
        vec![readable.id.clone(), broken.id.clone()],
    )
    .await;

    let error = break_row(&work, &broken.id).await;
    let read = read_all(&work, &on, &agent()).await;
    assert_eq!(read.unreadable, 0);
    assert_eq!(read.duties.len(), 1, "{read:?}");
    assert_eq!(
        read.duties[0].blocked_by,
        std::slice::from_ref(&readable.id),
        "named"
    );
    assert_eq!(read.duties[0].blocked_out_of_sight, 1, "the broken one");
    tells_nothing_of(&read, &broken.id, &error);
}

async fn ask_on(work: &WorkGraph, card: &WorkNode, key: &str) -> WorkNode {
    work.ask(
        &card.id,
        NewQuestion {
            key: key.to_owned(),
            author: Author::new("orch").expect("author"),
            title: format!("Approve {key}?"),
            body: "approve?".to_owned(),
            refs: Vec::new(),
            to: Vec::new(),
            terminal: None,
        },
        &limits(),
        &[],
    )
    .await
    .expect("asked")
}

/// A duty waits on a card whose own row cannot be read, and on a question on
/// such a card, in a column the reader sees and in one it may not. The read
/// opens, both blockers are counted out of sight, and neither the card's key
/// nor its error shows; before the rows broke, the seen ones were named.
#[tokio::test]
async fn card_duties_a_card_or_question_blocker_that_cannot_be_read_is_counted_out_of_sight() {
    for (column, key) in [("ready", "zq-seen"), ("vault", "zq-hidden")] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let on = card_in(&work, "on", "ready").await;
        let gate = card_in(&work, &format!("{key}-gate"), column).await;
        let asked_on = card_in(&work, &format!("{key}-asked"), column).await;
        let question = ask_on(&work, &asked_on, &format!("{key}-question")).await;
        assign(
            &work,
            &on,
            None,
            "b-an1",
            vec![gate.id.clone(), question.id.clone()],
        )
        .await;
        let named = duties(&work, &on, &agent()).await[0].blocked_by.len();
        assert_eq!(named, if column == "ready" { 2 } else { 0 }, "control");

        let gate_error = break_row(&work, &gate.id).await;
        let asked_error = break_row(&work, &asked_on.id).await;
        for sight in [agent(), writer_sight()] {
            let read = read_all(&work, &on, &sight).await;
            assert_eq!(read.unreadable, 0, "{column}: the card's own rows all read");
            assert_eq!(read.duties.len(), 1, "{column}: {read:?}");
            assert_eq!(read.duties[0].blocked_by, Vec::<NodeId>::new(), "{column}");
            assert_eq!(read.duties[0].blocked_out_of_sight, 2, "{column}: counted");
            tells_nothing_of(&read, &gate.id, &gate_error);
            tells_nothing_of(&read, &question.id, &asked_error);
            tells_nothing_of(&read, &asked_on.id, &asked_error);
            assert!(
                !format!("{read:?}").contains(key),
                "{column}: a broken card's key shows: {read:?}"
            );
        }
    }
}

/// A duty waits on a duty whose own row reads, on a card whose row cannot be
/// read, in a column the reader sees and in one it may not. The read opens,
/// the blocker is counted out of sight, and neither its id, its card's key nor
/// the card's error shows; before the card broke, the seen one was named.
#[tokio::test]
async fn card_duties_a_readable_blocker_on_a_card_that_cannot_be_read_is_counted_out_of_sight() {
    for (column, key) in [("ready", "zq-seen"), ("vault", "zq-hidden")] {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open(&dir).await;
        let on = card_in(&work, "on", "ready").await;
        let other = card_in(&work, &format!("{key}-other"), column).await;
        let blocker = assign(&work, &other, None, "b-an2", Vec::new()).await;
        assign(&work, &on, None, "b-an1", vec![blocker.id.clone()]).await;
        let named = duties(&work, &on, &agent()).await[0].blocked_by.len();
        assert_eq!(named, usize::from(column == "ready"), "control");

        let error = break_row(&work, &other.id).await;
        for sight in [agent(), writer_sight()] {
            let read = read_all(&work, &on, &sight).await;
            assert_eq!(read.unreadable, 0, "{column}: the card's own rows all read");
            assert_eq!(read.duties.len(), 1, "{column}: {read:?}");
            assert_eq!(read.duties[0].blocked_by, Vec::<NodeId>::new(), "{column}");
            assert_eq!(read.duties[0].blocked_out_of_sight, 1, "{column}: counted");
            tells_nothing_of(&read, &blocker.id, &error);
            tells_nothing_of(&read, &other.id, &error);
            assert!(
                !format!("{read:?}").contains(key),
                "{column}: the broken card's key shows: {read:?}"
            );
        }
    }
}
