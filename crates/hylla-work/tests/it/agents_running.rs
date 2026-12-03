//! Who is running now: each bound name whose lock is held, with the record that holds it and
//! the queue row it is on. Real SQLite for the work graph and the settings; the lock read is a
//! stand-in, but one test holds a real lock in a real folder. That the command line and the
//! board tools show this list is proved in `hylla-cli`.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{
    AgentState, AgentTypeDeclaration, AgentTypeFreshOrKept, BoardNames, BoardQueue, BoardSettled,
    NewAgentRecord, QueueStateMeans, SettingsDb, ShortId, WhenCutOff, shipped_board_queue,
    shipped_board_settled,
};
use hylla_work::queue_holder::{HolderUnknown, NameLock};
use hylla_work::{
    AgentsDetail, AgentsRunning, Assignment, AssignmentSet, Author, BoardColumns, DEVELOPER,
    DeclaredColumns, NewCard, QueueRules, Reader, Sight, WorkGraph, WorkLimits, WorkNode,
};
use time::OffsetDateTime;

/// The column agents may not see. The queue hands work out from it, so a row there can be
/// current.
const VAULT: &str = "vault";

/// The columns `declared` hands work out from, with [`VAULT`] the person's alone.
fn columns(declared: &BoardQueue) -> BoardColumns {
    BoardColumns::new(
        declared.eligible_columns.iter().map(String::as_str),
        &BTreeSet::from([VAULT.to_owned()]),
    )
}

/// The shipped settled columns.
fn settled() -> BoardSettled {
    shipped_board_settled().expect("the seed")
}

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

/// The shipped queue, declaring no event so a write lands the row alone, and handing work out
/// from [`VAULT`] too.
fn queue() -> BoardQueue {
    let mut queue = shipped_board_queue().expect("the shipped queue");
    queue.triggers.clear();
    queue.eligible_columns.push(VAULT.to_owned());
    queue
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

/// What an agent sees: [`VAULT`] is the person's alone.
fn agents() -> Sight {
    Sight::new(Reader::Agent, BTreeSet::from([VAULT.to_owned()]))
}

/// What the person sees.
fn person() -> Sight {
    Sight::new(Reader::Person, BTreeSet::from([VAULT.to_owned()]))
}

fn at(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds).expect("a time")
}

/// A work graph and settings on real files, with one agent type stored.
struct Board {
    _dir: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
    type_id: String,
}

impl Board {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
        let work = WorkGraph::open_at(&path, &cascade())
            .await
            .expect("open work graph");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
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
        let type_id = settings
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("a stored type")
            .id;
        Self {
            _dir: dir,
            work,
            settings,
            type_id,
        }
    }

    /// A board that declares [`queue`].
    async fn queued() -> Self {
        let board = Self::new().await;
        board
            .settings
            .setting_set(
                hylla_settings::BOARD_QUEUE_KEY,
                &serde_json::to_value(queue()).expect("the queue serializes"),
            )
            .await
            .expect("the queue");
        board
    }

    /// Binds each of `list` as a session connected now.
    async fn bind(&self, list: &[&str]) {
        for name in list {
            self.settings
                .board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bound");
        }
    }

    /// Declares the aliases `(older, current)`.
    async fn aliases(&self, pairs: &[(&str, &str)]) {
        let aliases: serde_json::Map<String, serde_json::Value> = pairs
            .iter()
            .map(|(old, new)| ((*old).to_owned(), serde_json::json!(new)))
            .collect();
        self.settings
            .setting_set(
                hylla_settings::BOARD_ALIASES_KEY,
                &serde_json::json!({ "aliases": aliases }),
            )
            .await
            .expect("aliases");
    }

    /// Saves an agent named `name` under `short_id`, starting, with a terminal.
    async fn started(&self, short_id: &str, name: &str) -> ShortId {
        self.saved(short_id, name, Some(format!("term-{short_id}")), None)
            .await
    }

    async fn saved(
        &self,
        short_id: &str,
        name: &str,
        terminal: Option<String>,
        host: Option<hylla_settings::AgentHostMark>,
    ) -> ShortId {
        let agent = NewAgentRecord {
            short_id: ShortId::parse(short_id).expect("a short id"),
            name: name.to_owned(),
            type_id: self.type_id.clone(),
            terminal,
            start_folder: Utf8PathBuf::from(format!("/agents/{short_id}")),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: at(1_800_000_000),
            host,
        };
        self.settings
            .agent_record_save(&agent)
            .await
            .expect("saved");
        agent.short_id
    }

    async fn card(&self, key: &str, column: &str) -> WorkNode {
        let eligible = queue().eligible_columns;
        self.work
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: Author::new("orch").expect("author"),
                    title: format!("Title of {key}"),
                    column: column.to_owned(),
                    body: "body".to_owned(),
                    to: Vec::new(),
                },
                &DeclaredColumns::new(eligible.iter().map(String::as_str)).expect("columns"),
            )
            .await
            .expect("card")
    }

    /// A first write of `duty` on `card` for `who` at `rank`, waiting, with no aliases.
    async fn assign(
        &self,
        card: &WorkNode,
        duty: Option<&str>,
        who: &str,
        rank: u32,
    ) -> Assignment {
        let (declared, sight, names) = (
            queue(),
            Sight::new(Reader::Agent, BTreeSet::new()),
            BoardNames::default(),
        );
        self.work
            .assignment_set(
                AssignmentSet {
                    card: card.id.clone(),
                    duty: duty.map(str::to_owned),
                    owner: Some("orch".to_owned()),
                    assignee: Some(who.to_owned()),
                    rank: Some(rank),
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
                    columns: &columns(&declared),
                    settled: &settled(),
                },
                &[who.to_owned()],
                &limits(),
            )
            .await
            .expect("assigned")
    }

    /// `row` started by its assignee `who`, seeing every column, with no aliases.
    async fn start(&self, who: &str, row: &Assignment) -> Assignment {
        let (declared, sight, names) = (
            queue(),
            Sight::new(Reader::Agent, BTreeSet::new()),
            BoardNames::default(),
        );
        self.work
            .assignment_report(
                who,
                &row.id,
                row.version,
                &state(QueueStateMeans::Active),
                None,
                QueueRules {
                    queue: &declared,
                    sight: &sight,
                    names: &names,
                    columns: &columns(&declared),
                    settled: &settled(),
                },
                &limits(),
            )
            .await
            .expect("started")
    }

    async fn list<L>(&self, sight: &Sight, lock: L) -> AgentsRunning
    where
        L: Fn(&[String]) -> NameLock,
    {
        self.list_with(sight, AgentsDetail::ALL, lock).await
    }

    async fn list_with<L>(&self, sight: &Sight, detail: AgentsDetail, lock: L) -> AgentsRunning
    where
        L: Fn(&[String]) -> NameLock,
    {
        hylla_work::agents_running(&self.work, &self.settings, sight, detail, lock)
            .await
            .expect("read")
    }
}

/// A lock read where each name of `held` is held, each of `free` ran and is free, and every
/// other has no lock file.
fn locks<'a>(held: &'a [&'a str], free: &'a [&'a str]) -> impl Fn(&[String]) -> NameLock + 'a {
    move |all: &[String]| {
        if all.iter().any(|n| held.contains(&n.as_str())) {
            NameLock::Held
        } else if all.iter().any(|n| free.contains(&n.as_str())) {
            NameLock::Free
        } else {
            NameLock::NoLockFile
        }
    }
}

fn names(read: &AgentsRunning) -> Vec<&str> {
    read.running.iter().map(|a| a.name.as_str()).collect()
}

/// It fails when a held name is not listed with its record, or a free name or one with no lock
/// file is listed.
#[tokio::test]
async fn agents_running_lists_a_held_name_with_its_record_and_no_free_or_unmade_lock() {
    let board = Board::new().await;
    board.bind(&["b-live", "b-gone", "b-never"]).await;
    let id = board.started("aaaaaa", "b-live").await;
    board
        .settings
        .agent_record_mark_living(&id)
        .await
        .expect("living");

    let read = board.list(&agents(), locks(&["b-live"], &["b-gone"])).await;
    assert_eq!(names(&read), ["b-live"], "{read:?}");
    assert_eq!(read.unread, None);
    assert!(!read.queue_declared, "no queue is declared");
    let agent = read.running[0].agent.as_ref().expect("its record");
    assert_eq!(agent.short_id, "aaaaaa");
    assert_eq!(agent.type_name, "builder");
    assert_eq!(agent.state, AgentState::Living);
    assert_eq!(agent.terminal.as_deref(), Some("term-aaaaaa"));
    assert_eq!(read.running[0].work, None, "no queue, no row");
}

/// It fails when a lock that cannot be read lists its name, the read does not say so, or it
/// names a later unread lock than the first; or when no folder reads as anything but unread.
#[tokio::test]
async fn agents_running_an_unread_lock_lists_nothing_and_says_why() {
    let board = Board::new().await;
    board.bind(&["b-live", "b-unread", "b-wrong"]).await;
    let lock = |all: &[String]| match all[0].as_str() {
        "b-live" => NameLock::Held,
        "b-wrong" => NameLock::Unread(HolderUnknown::NotRegular),
        _ => NameLock::Unread(HolderUnknown::UnsupportedPlatform),
    };
    let read = board.list(&agents(), lock).await;
    assert_eq!(names(&read), ["b-live"]);
    assert_eq!(read.unread, Some(HolderUnknown::UnsupportedPlatform));

    let none = board.list(&agents(), hylla_work::send_locks(None)).await;
    assert!(none.running.is_empty(), "{none:?}");
    assert_eq!(none.unread, Some(HolderUnknown::Missing));
}

/// It fails when a held name with no record is left out, or a record alone lists a name.
#[tokio::test]
async fn agents_running_a_record_alone_proves_nothing_and_a_lock_alone_does() {
    let board = Board::new().await;
    board
        .bind(&["b-bare", "b-starting", "b-living", "b-free"])
        .await;
    board.started("aaaaaa", "b-starting").await;
    let living = board.started("bbbbbb", "b-living").await;
    board
        .settings
        .agent_record_mark_living(&living)
        .await
        .expect("living");
    let read = board
        .list(&agents(), locks(&["b-bare"], &["b-free", "b-living"]))
        .await;
    assert_eq!(names(&read), ["b-bare"], "{read:?}");
    assert_eq!(read.running[0].agent, None, "no record holds b-bare");
}

/// It fails when an ended record, which no longer holds its name, is shown for that name while
/// a program without a record holds its lock, or is shown in place of the record that holds
/// the name now.
#[tokio::test]
async fn agents_running_never_shows_an_ended_record_for_a_held_name() {
    let board = Board::new().await;
    board.bind(&["b-again"]).await;
    let ended = board.started("aaaaaa", "b-again").await;
    board
        .settings
        .agent_record_mark_living(&ended)
        .await
        .expect("living");
    board
        .settings
        .agent_record_mark_ended(&ended, at(1_800_000_100))
        .await
        .expect("ended");

    let bare = board.list(&agents(), locks(&["b-again"], &[])).await;
    assert_eq!(names(&bare), ["b-again"], "{bare:?}");
    assert_eq!(
        bare.running[0].agent, None,
        "no record holds b-again: {bare:?}"
    );

    board.started("bbbbbb", "b-again").await;
    let read = board.list(&agents(), locks(&["b-again"], &[])).await;
    assert_eq!(
        read.running[0].agent.as_ref().map(|a| a.short_id.as_str()),
        Some("bbbbbb"),
        "{read:?}"
    );
}

/// It fails when a lost record whose lock is not held is listed, or one whose lock is held is
/// not listed as lost.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn agents_running_a_lost_record_is_listed_only_while_its_lock_is_held() {
    let board = Board::new().await;
    board.bind(&["b-lost"]).await;
    let hosts = tempfile::tempdir().expect("hosts");
    let host = hylla_settings::AgentHost::claim(hosts.path()).expect("claim");
    board.saved("cccccc", "b-lost", None, host.mark()).await;
    drop(host);
    let pass = board
        .settings
        .agent_records_lost_pass(hosts.path(), None)
        .await
        .expect("pass");
    assert_eq!(pass.marked_lost.len(), 1, "{pass}");

    let free = board.list(&agents(), locks(&[], &["b-lost"])).await;
    assert!(free.running.is_empty(), "a lost record alone: {free:?}");
    let held = board.list(&agents(), locks(&["b-lost"], &[])).await;
    assert_eq!(names(&held), ["b-lost"]);
    assert_eq!(
        held.running[0].agent.as_ref().map(|a| a.state),
        Some(AgentState::Lost)
    );
}

/// It fails when the row an agent is on is not named with its card, or a next or waiting row
/// is given as the one it is on.
#[tokio::test]
async fn agents_running_names_the_current_row_and_no_next_or_waiting_one() {
    let board = Board::queued().await;
    board.bind(&["b-on", "b-next"]).await;
    let ready = queue().eligible_columns[0].clone();
    let on = board.card("on", &ready).await;
    let later = board.card("later", &ready).await;
    let row = board.assign(&on, Some("build"), "b-on", 2).await;
    board.start("b-on", &row).await;
    board.assign(&later, None, "b-on", 3).await;
    board.assign(&later, Some("check"), "b-next", 1).await;

    let read = board.list(&agents(), locks(&["b-on", "b-next"], &[])).await;
    assert!(read.queue_declared);
    assert_eq!(names(&read), ["b-next", "b-on"], "sorted by name");
    assert_eq!(read.running[0].work, None, "b-next has only a next row");
    let work = read.running[1].work.as_ref().expect("b-on is on a row");
    assert_eq!(work.assignment.as_ref(), Some(&row.id));
    assert_eq!(work.card_key, "on");
    assert_eq!(work.card_title, "Title of on");
    assert_eq!(work.duty.as_deref(), Some("build"));
    assert_eq!(work.state, Some(state(QueueStateMeans::Active)));
    assert_eq!(work.rank, Some(2));
}

/// A board with one agent `b-on` running, its record holding the name with a terminal, and
/// started on a row of rank 2 on card `on` with duty `build`.
async fn one_running_on_a_row() -> (Board, Assignment) {
    let board = Board::queued().await;
    board.bind(&["b-on"]).await;
    board.started("aaaaaa", "b-on").await;
    let ready = queue().eligible_columns[0].clone();
    let on = board.card("on", &ready).await;
    let row = board.assign(&on, Some("build"), "b-on", 2).await;
    let row = board.start("b-on", &row).await;
    (board, row)
}

/// Each of the four details gives exactly its fields and leaves the rest `None`, in every
/// entry, and says what it left out; the name, the record's short id, type and state, and the
/// row's card and duty are given under every detail.
///
/// It fails when the read ignores the detail: a terminal or a row's assignment id, state or rank
/// reaches a reader whose detail leaves it out, or is missing for one whose detail gives it.
/// Red: in `agents_running`, `terminal: record.agent.terminal.filter(|_| detail.terminal)`
/// becomes `terminal: record.agent.terminal`; or `assignment: detail.rows.then_some(row.id)`
/// becomes `assignment: Some(row.id)`.
#[tokio::test]
async fn agents_running_gives_each_detail_exactly_its_fields() {
    let (board, row) = one_running_on_a_row().await;
    for (terminal, rows) in [(true, true), (true, false), (false, true), (false, false)] {
        let detail = AgentsDetail { terminal, rows };
        let read = board
            .list_with(&agents(), detail, locks(&["b-on"], &[]))
            .await;
        let what = format!("terminal {terminal}, rows {rows}: {read:?}");
        assert_eq!(read.detail, detail, "{what}");
        assert_eq!(names(&read), ["b-on"], "{what}");
        let agent = read.running[0].agent.as_ref().expect("its record");
        assert_eq!(
            (
                agent.short_id.as_str(),
                agent.type_name.as_str(),
                agent.state
            ),
            ("aaaaaa", "builder", AgentState::Starting),
            "{what}"
        );
        assert_eq!(
            agent.terminal.as_deref(),
            terminal.then_some("term-aaaaaa"),
            "{what}"
        );
        let work = read.running[0].work.as_ref().expect("its row");
        assert_eq!(
            (work.card_key.as_str(), work.card_title.as_str()),
            ("on", "Title of on"),
            "{what}"
        );
        assert_eq!(work.duty.as_deref(), Some("build"), "{what}");
        assert_eq!(work.assignment.as_ref(), rows.then_some(&row.id), "{what}");
        assert_eq!(
            work.state,
            rows.then(|| state(QueueStateMeans::Active)),
            "{what}"
        );
        assert_eq!(work.rank, rows.then_some(2), "{what}");
    }
}

/// What a detail says it leaves out, by the names every client gives the fields.
///
/// It fails when a field left out is not named, or one given is: a client could not then tell
/// a field left out from an empty one.
#[test]
fn a_detail_names_the_fields_it_leaves_out() {
    let named = |terminal, rows| AgentsDetail { terminal, rows }.withheld();
    assert_eq!(named(true, true), Vec::<&str>::new());
    assert_eq!(AgentsDetail::ALL.withheld(), Vec::<&str>::new());
    assert_eq!(named(false, true), ["agent.terminal"]);
    assert_eq!(
        named(true, false),
        ["work.assignment_id", "work.state", "work.rank"]
    );
    assert_eq!(
        named(false, false),
        [
            "agent.terminal",
            "work.assignment_id",
            "work.state",
            "work.rank"
        ]
    );
}

/// It fails when a row on a card the reader may not see is named to an agent's sight, or not
/// named to the person's.
#[tokio::test]
async fn agents_running_a_private_row_is_named_only_to_the_person() {
    let board = Board::queued().await;
    board.bind(&["b-x"]).await;
    let secret = board.card("secret", VAULT).await;
    let row = board.assign(&secret, None, "b-x", 1).await;
    board.start("b-x", &row).await;

    let agent = board.list(&agents(), locks(&["b-x"], &[])).await;
    assert_eq!(names(&agent), ["b-x"], "the agent is listed");
    assert_eq!(agent.running[0].work, None, "with no row: {agent:?}");
    assert!(!format!("{agent:?}").contains("secret"), "{agent:?}");

    let person = board.list(&person(), locks(&["b-x"], &[])).await;
    let work = person.running[0].work.as_ref().expect("the person sees it");
    assert_eq!(work.card_key, "secret");
    assert_eq!(work.card_title, "Title of secret");
}

/// It fails when a session holding its older name's lock is listed twice, or under the older
/// name, or loses the record or the row kept under that name.
#[tokio::test]
async fn agents_running_an_older_name_is_its_current_session() {
    let board = Board::queued().await;
    board.bind(&["b-old", "b-new"]).await;
    let ready = queue().eligible_columns[0].clone();
    let on = board.card("on", &ready).await;
    let row = board.assign(&on, None, "b-old", 1).await;
    board.start("b-old", &row).await;
    board.started("dddddd", "b-old").await;
    board.aliases(&[("b-old", "b-new")]).await;

    let read = board.list(&agents(), locks(&["b-old"], &[])).await;
    assert_eq!(names(&read), ["b-new"], "{read:?}");
    assert_eq!(
        read.running[0].agent.as_ref().map(|a| a.short_id.as_str()),
        Some("dddddd")
    );
    assert_eq!(
        read.running[0].work.as_ref().map(|w| w.card_key.as_str()),
        Some("on")
    );
}

/// It fails when the person is listed, under any name, or the list is not sorted.
#[tokio::test]
async fn agents_running_never_lists_the_person_and_sorts_by_name() {
    let board = Board::new().await;
    board.bind(&["b-zed", "b-amy"]).await;
    board
        .settings
        .setting_set(
            &format!("{}{DEVELOPER}", hylla_settings::BOARD_IDENTITY_KEY_PREFIX),
            &serde_json::json!({"uuid": "u-person", "bound_at": "2026-11-01T00:00:00Z",
                                "last_seen": "2026-11-01T00:00:00Z"}),
        )
        .await
        .expect("the person as an identity");
    let all_held = |_: &[String]| NameLock::Held;
    let read = board.list(&person(), all_held).await;
    assert_eq!(names(&read), ["b-amy", "b-zed"], "{read:?}");
}

/// It fails when the list keeps the order the names are bound in: an older name read first
/// can mean a current name that sorts last.
#[tokio::test]
async fn agents_running_sorts_by_current_name_not_by_older_name() {
    let board = Board::new().await;
    board.bind(&["b-aa", "b-mm", "b-zz"]).await;
    board.aliases(&[("b-aa", "b-zz")]).await;
    let read = board.list(&agents(), locks(&["b-aa", "b-mm"], &[])).await;
    assert_eq!(names(&read), ["b-mm", "b-zz"], "{read:?}");
}

/// It fails when the read writes to the work graph or the settings.
#[tokio::test]
async fn agents_running_writes_nothing() {
    let board = Board::queued().await;
    board.bind(&["b-x"]).await;
    board.started("eeeeee", "b-x").await;
    let ready = queue().eligible_columns[0].clone();
    let on = board.card("on", &ready).await;
    let row = board.assign(&on, None, "b-x", 1).await;
    board.start("b-x", &row).await;

    let mark = board.work.high_water().await.expect("mark");
    let names_before = board.settings.board_names().await.expect("names");
    let records_before = board
        .settings
        .agent_record_list(None)
        .await
        .expect("records");
    let read = board.list(&agents(), locks(&["b-x"], &[])).await;
    assert!(read.running[0].work.is_some(), "control: the row was read");
    assert_eq!(board.work.high_water().await.expect("mark"), mark);
    assert_eq!(
        board.settings.board_names().await.expect("names"),
        names_before
    );
    assert_eq!(
        board
            .settings
            .agent_record_list(None)
            .await
            .expect("records"),
        records_before
    );
}

/// It fails when a real held lock is not listed, a dropped one still is, or the read takes a
/// lock or makes a lock file: a name it read has no lock file and is claimed by a new holder
/// after it.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn agents_running_reads_real_locks_and_claims_none() {
    let board = Board::new().await;
    board.bind(&["b-live", "b-never"]).await;
    let sessions = tempfile::tempdir().expect("sessions");
    let claim = hylla_settings::claim_board_name(sessions.path(), "b-live").expect("held");

    let read = board
        .list(&agents(), hylla_work::send_locks(Some(sessions.path())))
        .await;
    assert_eq!(names(&read), ["b-live"], "{read:?}");
    assert_eq!(read.unread, None);
    assert_eq!(
        hylla_work::send_locks(Some(sessions.path()))(&["b-never".to_owned()]),
        NameLock::NoLockFile,
        "the read made no lock file for a name it read"
    );
    let never = hylla_settings::claim_board_name(sessions.path(), "b-never")
        .expect("the read took no lock on a name it read");
    drop(never);

    drop(claim);
    let gone = board
        .list(&agents(), hylla_work::send_locks(Some(sessions.path())))
        .await;
    assert!(gone.running.is_empty(), "{gone:?}");
    let again = hylla_settings::claim_board_name(sessions.path(), "b-live")
        .expect("the read took no lock on a free name");
    drop(again);
}
