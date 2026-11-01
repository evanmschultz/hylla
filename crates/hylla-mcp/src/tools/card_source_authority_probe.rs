//! What a card write does when the authority it was checked against changes
//! before its commit. The real handlers run on real `work.db` and `settings.db`
//! files; a second writer changes the fact over its own connections while the
//! write is held after its caller's reads and before storage admits it.
//!
//! Controls assert. The race cases print what landed as `OBS` lines and assert
//! only that the write took the route under test: which order is right is a
//! ruling this file does not make.
//!
//! The handlers are called past MCP dispatch, so nothing here covers the
//! dispatch gate. The held [`WorkGraph`] is built through the storage port, so
//! it carries no declared stale-snapshot retry; no case here reaches one.
//!
//! `history_*` tests hold what an agent's card history shows of a version from
//! a private column. `private_era_*` tests hold what the thread lines and search
//! keep of a title, recipient or file changed while the column was private, each
//! beside a public control. A negative assertion follows asserts that its
//! fixture wrote what it denies, so it fails for the leak and never for a
//! fixture fault.
//!
//! A test named `*_limit*` pins a stated limit: what a read does, so that a
//! change to it is seen. It does not say the behaviour is wanted. Its comment
//! names the ruling, the open question or the card it rests on.
//!
//! Not covered: the person's own history, and the CLI and devserver history
//! routes, which carry no reader. Nor `hylla_fe_api`'s comment and answer routes:
//! that crate reaches `hylla-runtime`, which this crate must not reach even as a
//! dev-dependency, because `no_dependency_path_reaches_the_minting_crate` reads the
//! lockfile. The `*_taken_off_*` tests make the two calls those routes make instead.

use std::sync::Arc;
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_settings::SettingsDb;
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{Author, NewCard, WorkEdgeKind, WorkGraph, WorkNodeKind};

use super::*;
use crate::ScopeBinding;
use crate::testing::{AddressedGate, Faulty};

const KEY: &str = "target";
const AGENT: &str = "agent-a";
const WAIT: Duration = Duration::from_secs(30);
/// Everyone an addressed row could reach in these fixtures.
const NAMES: [&str; 3] = ["orch", AGENT, "watcher"];

struct Rig {
    _dir: tempfile::TempDir,
    db_path: Utf8PathBuf,
    settings_path: Utf8PathBuf,
    cascade: Cascade,
    gate: Arc<AddressedGate>,
    real: Arc<SqliteStorage>,
    /// Reads rows and makes the second writer's changes, on its own connections.
    witness: WorkGraph,
    witness_settings: SettingsDb,
    held: Option<WorkGraph>,
}

/// One durable read of the target card and everything that hangs off it.
#[derive(Debug, PartialEq, Eq, Clone)]
struct Rows {
    uuid: String,
    column: Option<String>,
    versions: Vec<(String, Option<String>)>,
    thread: Vec<String>,
    addressed: Vec<(String, Vec<String>)>,
    /// Every row at this pin, on any card: an extra write shows here even where
    /// no row above names it.
    total_rows: usize,
    card_edges: String,
}

impl Rig {
    async fn new() -> Self {
        Self::with_maker("developer").await
    }

    /// Only a card's maker may edit it, and the person's name is refused to an
    /// MCP editor, so the rival-edit control needs a card an agent made.
    async fn with_maker(maker: &str) -> Self {
        let dir = tempfile::tempdir().expect("fixture");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let db_path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let settings_path =
            Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let real = Arc::new(
            hylla_work::open_sqlite_at(&db_path, &cascade)
                .await
                .expect("the real work store"),
        );
        let gate = Arc::new(AddressedGate::default());
        let faulted = Faulty {
            addressed_gate: Some(Arc::clone(&gate)),
            ..Faulty::over(Arc::clone(&real) as Arc<dyn hylla_storage::Storage>)
        };
        let held = WorkGraph::from_storage(Arc::new(faulted))
            .await
            .expect("held graph");
        let witness = WorkGraph::open_at(&db_path, &cascade)
            .await
            .expect("second connection");
        let witness_settings = SettingsDb::open(&settings_path)
            .await
            .expect("second settings connection");
        hylla_work::board_columns(&witness_settings)
            .await
            .expect("columns");
        witness_settings
            .vocab_column_declare("secret", 99)
            .await
            .expect("column");
        let rig = Self {
            _dir: dir,
            db_path,
            settings_path,
            cascade,
            gate,
            real,
            witness,
            witness_settings,
            held: Some(held),
        };
        rig.witness
            .create_card(
                NewCard {
                    key: KEY.into(),
                    title: "Target".into(),
                    body: "body".into(),
                    column: "backlog".into(),
                    author: Author::new(maker).expect("author"),
                    to: vec!["watcher".into()],
                },
                &hylla_work::DeclaredColumns::new(["backlog", "secret"]).expect("columns"),
            )
            .await
            .expect("card");
        rig
    }

    /// The server under test: the held graph, with its own settings connection.
    async fn server(&mut self, pin: Option<CardPin>) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("corpus");
        let settings = SettingsDb::open(&self.settings_path)
            .await
            .expect("settings connection");
        let mut server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_notify(hylla_config::NotifyConfig::Disabled)
            .with_settings(settings)
            .with_work(self.held.take().expect("one server per rig"));
        if let Some(pin) = pin {
            server = server.with_card_pin(pin);
        }
        server
    }

    /// The server under test with no `settings.db` wired at all.
    async fn server_without_settings(&mut self) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("corpus");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_notify(hylla_config::NotifyConfig::Disabled)
            .with_work(self.held.take().expect("one server per rig"))
    }

    /// A rival server on connections of its own, the second real writer.
    async fn rival(&self) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("corpus");
        let settings = SettingsDb::open(&self.settings_path)
            .await
            .expect("settings connection");
        let work = WorkGraph::open_at(&self.db_path, &self.cascade)
            .await
            .expect("rival work connection");
        let mut limits = Cascade::new();
        limits.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_notify(hylla_config::NotifyConfig::Disabled)
            .with_settings(settings)
            .with_work_limits(hylla_work::WorkLimits::resolve(&limits).expect("limits"))
            .with_work(work)
    }

    async fn rows(&self) -> Rows {
        let id = self
            .witness
            .id_for(WorkNodeKind::Card, KEY)
            .expect("card id");
        let head = self.witness.head().await.expect("head");
        let card = head.node(&id).expect("card");
        let versions = self
            .witness
            .history(&id)
            .await
            .expect("history")
            .into_iter()
            .map(|v| (v.node.uuid.to_string(), v.node.column))
            .collect();
        let mut thread = Vec::new();
        for item in head.sources_into(&id, WorkEdgeKind::On) {
            let node = head.node(&item).expect("thread item");
            thread.push(format!(
                "{} version {} {:?} by {} to {:?} change {:?}: {}",
                node.id,
                node.uuid,
                node.kind,
                node.author.as_str(),
                node.to,
                node.change,
                node.body
            ));
        }
        thread.sort();
        let total_rows = head.rows_read();
        let card_edges = format!("{:?}", head.edges_from(&id).expect("card edges"));
        let mut addressed = Vec::new();
        for name in NAMES {
            let ids = self
                .witness
                .recipient_ids_at(&[name.to_owned()], head.at())
                .await
                .expect("addressed projection");
            addressed.push((
                name.to_owned(),
                ids.into_iter().map(|id| id.to_string()).collect(),
            ));
        }
        Rows {
            uuid: card.uuid.to_string(),
            column: card.column,
            versions,
            thread,
            addressed,
            total_rows,
            card_edges,
        }
    }

    async fn make_private(&self, column: &str, private: bool) {
        self.witness_settings
            .board_column_set_private(column, private)
            .await
            .expect("the second writer's privacy change");
    }

    /// Runs `during` once the write is held, then lets it go.
    async fn while_held(&self, during: impl std::future::Future<Output = ()>) {
        tokio::time::timeout(WAIT, self.gate.reached())
            .await
            .expect("the write never reached the storage boundary: wrong route");
        during.await;
        self.gate.release();
    }

    /// Every closure on the writer that had begun has now ended.
    async fn writer_settled(&self, ended_before: u64) {
        tokio::time::timeout(WAIT, async {
            while self.real.write_timing().operation_ns == ended_before {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the write's closure never ended");
    }
}

fn move_to(column: &str) -> CardMoveParams {
    CardMoveParams {
        card_key: KEY.into(),
        author: "orch".into(),
        column: column.into(),
        position: None,
    }
}

fn pinned_comment() -> CardCommentParams {
    CardCommentParams {
        card_id: Some(KEY.into()),
        agent_id: Some(AGENT.into()),
        card_key: None,
        author: None,
        body: "note".into(),
        escalate: false,
        label: None,
        notify: None,
        to: Vec::new(),
        links: Vec::new(),
    }
}

fn observe<T: std::fmt::Debug, E: std::fmt::Display>(
    case: &str,
    outcome: &Result<T, E>,
    before: &Rows,
    after: &Rows,
) {
    let answered = match outcome {
        Ok(_) => "Ok".to_owned(),
        Err(error) => format!("Err({error})"),
    };
    eprintln!(
        "OBS {case}: answered {answered}\nOBS {case}: before {before:#?}\nOBS {case}: after {after:#?}"
    );
}

#[tokio::test]
async fn case1_control_unchanged_authority_commits_once() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let before = rig.rows().await;
    rig.gate.arm();
    let (moved, ()) = tokio::join!(
        server.run_card_move(move_to("secret")),
        rig.while_held(async {})
    );
    let after = rig.rows().await;
    observe("case1", &moved, &before, &after);
    moved.expect("an unchanged move lands");
    assert_eq!(rig.gate.reaches(), 1, "one write at the boundary");
    assert_eq!(after.column.as_deref(), Some("secret"));
    assert_eq!(after.versions.len(), before.versions.len() + 1);
}

#[tokio::test]
async fn case2_control_target_edit_in_the_pause_is_refused_by_cas() {
    let mut rig = Rig::with_maker("orch").await;
    let server = rig.server(None).await;
    let rival = rig.rival().await;
    rig.gate.arm();
    let before = rig.rows().await;
    let (moved, ()) = tokio::join!(
        server.run_card_move(move_to("secret")),
        rig.while_held(async {
            rival
                .run_card_edit(CardEditParams {
                    card_key: KEY.into(),
                    author: "orch".into(),
                    version: None,
                    title: Some("Edited by the rival".into()),
                    body: None,
                    links: None,
                    to: None,
                    editors: None,
                })
                .await
                .expect("the rival's edit lands");
        })
    );
    let after = rig.rows().await;
    observe("case2", &moved, &before, &after);
    let refusal = moved.expect_err("a stale card must not land");
    assert!(
        matches!(
            &refusal,
            CardToolError::Refused { source, .. } | CardToolError::Work { source, .. }
                if matches!(**source, WorkError::Drift { .. })
        ),
        "the refusal must be the card's drift, not another check: {refusal:?}"
    );
    assert_eq!(rig.gate.reaches(), 1, "one write at the boundary");
    assert_eq!(after.column.as_deref(), Some("backlog"), "no second write");
    assert_eq!(
        after.versions.len(),
        before.versions.len() + 1,
        "only the rival's"
    );
}

#[tokio::test]
async fn case3_destination_made_private_after_boards_second_read() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    rig.gate.arm();
    let before = rig.rows().await;
    let (moved, ()) = tokio::join!(
        server.run_card_move(move_to("secret")),
        rig.while_held(rig.make_private("secret", true))
    );
    let after = rig.rows().await;
    observe("case3", &moved, &before, &after);
    assert_eq!(rig.gate.reaches(), 1, "the write took the route under test");
}

#[tokio::test]
async fn case4_control_destination_private_at_plan_time_is_refused_before_the_boundary() {
    let mut rig = Rig::new().await;
    rig.make_private("secret", true).await;
    let server = rig.server(None).await;
    rig.gate.arm();
    let before = rig.rows().await;
    let moved = server.run_card_move(move_to("secret")).await;
    let after = rig.rows().await;
    observe("case4", &moved, &before, &after);
    assert!(
        matches!(moved, Err(CardToolError::PrivateColumn { .. })),
        "the plan's check refuses: {moved:?}"
    );
    assert_eq!(rig.gate.reaches(), 0, "nothing reached storage");
    assert_eq!(after, before, "no row moved");
}

fn agent_pin() -> CardPin {
    CardPin::from_optional_parts(Some(KEY.into()), Some(AGENT.into()))
        .expect("pin")
        .expect("bound")
}

#[tokio::test]
async fn case5_control_pinned_comment_with_source_column_unchanged_lands() {
    let mut rig = Rig::new().await;
    let server = rig.server(Some(agent_pin())).await;
    rig.gate.arm();
    let before = rig.rows().await;
    let (written, ()) = tokio::join!(
        server.run_card_comment(pinned_comment()),
        rig.while_held(async {})
    );
    let after = rig.rows().await;
    observe("case5-control", &written, &before, &after);
    written.expect("the pinned agent's comment lands");
    assert_eq!(
        rig.gate.reaches(),
        1,
        "the comment takes the addressed route"
    );
    assert_eq!(after.thread.len(), before.thread.len() + 1);
}

#[tokio::test]
async fn case5_source_column_made_private_during_a_pinned_comment() {
    let mut rig = Rig::new().await;
    let server = rig.server(Some(agent_pin())).await;
    rig.gate.arm();
    let before = rig.rows().await;
    let (written, ()) = tokio::join!(
        server.run_card_comment(pinned_comment()),
        rig.while_held(rig.make_private("backlog", true))
    );
    let after = rig.rows().await;
    observe("case5", &written, &before, &after);
    assert_eq!(
        rig.gate.reaches(),
        1,
        "the comment took the route under test"
    );
}

/// The handler's future itself is dropped while it waits at the gate, as an
/// aborted task's would be at its next await. Nothing has been sent to storage.
#[tokio::test]
async fn case6a_handler_future_dropped_before_forwarding() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    rig.gate.arm();
    let before = rig.rows().await;
    let mut handler = Box::pin(server.run_card_move(move_to("secret")));
    tokio::select! {
        answered = &mut handler => panic!("the handler ended before the gate: {answered:?}"),
        () = rig.gate.reached() => {}
    }
    drop(handler);
    rig.gate.release();
    let after = rig.rows().await;
    eprintln!(
        "OBS case6a: dropped before forwarding\nOBS case6a: before {before:#?}\nOBS case6a: after {after:#?}"
    );
    assert_eq!(rig.gate.reaches(), 1, "the write reached the boundary");
    assert_eq!(after, before, "a write never forwarded leaves no row");
}

/// A rival lock holds the write's `BEGIN IMMEDIATE` inside SQLite's declared
/// wait. The writer's blocking-pool queue time rises only once the closure has
/// begun, so the future is dropped with that closure truly running.
async fn run_case6b(drop_handler: bool) -> (Rows, Rows, &'static str) {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let rival = rusqlite::Connection::open(rig.db_path.as_std_path()).expect("rival connection");
    rival.execute_batch("BEGIN IMMEDIATE").expect("rival lock");
    rig.gate.arm();
    let before = rig.rows().await;
    let mut handler = Box::pin(server.run_card_move(move_to("secret")));
    tokio::select! {
        answered = &mut handler => panic!("the handler ended before the gate: {answered:?}"),
        () = rig.gate.reached() => {}
    }
    let timing = rig.real.write_timing();
    eprintln!(
        "OBS case6b lock retries at the boundary {:?}",
        rig.real.lock_retry_snapshot()
    );
    rig.gate.release();
    tokio::select! {
        answered = &mut handler => panic!("the handler ended under the rival's lock: {answered:?}"),
        () = async {
            while rig.real.write_timing().queue_ns == timing.queue_ns {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        } => {}
    }
    let answered = if drop_handler {
        drop(handler);
        rival.execute_batch("ROLLBACK").expect("rival release");
        rig.writer_settled(timing.operation_ns).await;
        "dropped"
    } else {
        rival.execute_batch("ROLLBACK").expect("rival release");
        handler.await.expect("the undropped write lands");
        "Ok"
    };
    let after = rig.rows().await;
    eprintln!(
        "OBS case6b write timing at the boundary {timing:?}, at the end {:?}, lock retries {:?}",
        rig.real.write_timing(),
        rig.real.lock_retry_snapshot()
    );
    assert_eq!(rig.gate.reaches(), 1, "one write at the boundary");
    (before, after, answered)
}

#[tokio::test]
async fn case6b_control_undropped_write_under_the_rival_lock_lands() {
    let (before, after, answered) = run_case6b(false).await;
    eprintln!(
        "OBS case6b-control: {answered}\nOBS case6b-control: before {before:#?}\nOBS case6b-control: after {after:#?}"
    );
    assert_eq!(after.column.as_deref(), Some("secret"));
}

#[tokio::test]
async fn case6b_handler_future_dropped_with_the_closure_running() {
    let (before, after, answered) = run_case6b(true).await;
    eprintln!(
        "OBS case6b: {answered}\nOBS case6b: before {before:#?}\nOBS case6b: after {after:#?}"
    );
}

/// What the person writes through their own route, as the app does it.
struct Person<'a> {
    board: Board<'a>,
    work: &'a WorkGraph,
    limits: hylla_work::WorkLimits,
}

impl<'a> Person<'a> {
    fn of(rig: &'a Rig) -> Self {
        let mut limits = Cascade::new();
        limits.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
        Self {
            board: Board::new(&rig.witness, &rig.witness_settings),
            work: &rig.witness,
            limits: hylla_work::WorkLimits::resolve(&limits).expect("limits"),
        }
    }

    fn me() -> Author {
        Author::new("developer").expect("author")
    }

    async fn card(&self, key: &str) -> hylla_work::WorkNode {
        let id = self.work.id_for(WorkNodeKind::Card, key).expect("card id");
        self.work.node(&id).await.expect("card")
    }

    async fn edit(&self, key: &str, body: &str) {
        let card = self.card(key).await;
        self.board
            .edit(&card, &Self::me(), None, Some(body.into()), &self.limits)
            .await
            .expect("the person edits");
    }

    async fn move_to(&self, key: &str, column: &str) {
        let card = self.card(key).await;
        self.board
            .place_outcome(&card, &Self::me(), column, None)
            .await
            .expect("the person moves");
    }

    async fn born_in(&self, key: &str, column: &str, body: &str) {
        self.made(key, key, column, body, &["watcher"]).await;
    }

    async fn made(&self, key: &str, title: &str, column: &str, body: &str, to: &[&str]) {
        self.work
            .create_card(
                NewCard {
                    key: key.into(),
                    title: title.into(),
                    body: body.into(),
                    column: column.into(),
                    author: Self::me(),
                    to: to.iter().map(|name| (*name).to_owned()).collect(),
                },
                &hylla_work::DeclaredColumns::new([column]).expect("columns"),
            )
            .await
            .expect("card");
    }

    async fn rename(&self, key: &str, title: &str) {
        let card = self.card(key).await;
        self.board
            .edit(&card, &Self::me(), Some(title.into()), None, &self.limits)
            .await
            .expect("the person renames");
    }

    async fn rename_with_text(&self, key: &str, title: &str, body: &str) {
        let card = self.card(key).await;
        self.board
            .edit(
                &card,
                &Self::me(),
                Some(title.into()),
                Some(body.into()),
                &self.limits,
            )
            .await
            .expect("the person renames and edits");
    }

    async fn send_to(&self, key: &str, to: &[&str]) {
        let card = self.card(key).await;
        self.board
            .set_recipients(
                &card,
                &Self::me(),
                to.iter().map(|name| (*name).to_owned()).collect(),
            )
            .await
            .expect("the person changes who it goes to");
    }

    /// A links-only edit, the write the person's file link and its removal make.
    async fn set_links(&self, key: &str, links: hylla_work::ItemLinks) {
        let card = self.card(key).await;
        self.board
            .edit_with_links(&card, &Self::me(), None, None, Some(links), &self.limits)
            .await
            .expect("the person changes the links");
    }

    /// The links-only edit naming exactly `links`.
    async fn link_all(&self, rig: &Rig, key: &str, links: Vec<hylla_work::NewLink>) {
        self.set_links(
            key,
            hylla_work::ItemLinks {
                links,
                names: rig.witness_settings.board_names().await.expect("names"),
            },
        )
        .await;
    }

    async fn pin(&self, key: &str) {
        let card = self.card(key).await;
        self.board
            .pin(&card, &Self::me(), true)
            .await
            .expect("the person pins");
    }

    /// A link to a real file, returning its project, which the caller keeps
    /// while the link lives, and the path it pins. The project lies apart from
    /// the rig's data folder, from which nothing is ever attached.
    async fn file_link(&self, rig: &Rig) -> (tempfile::TempDir, String, hylla_work::NewLink) {
        let settings = &rig.witness_settings;
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        settings
            .seed_default_attachment_folder()
            .await
            .expect("folder");
        let project = tempfile::tempdir().expect("project");
        let folder = std::fs::canonicalize(project.path()).expect("real");
        let file = folder.join(CUT_FILE);
        std::fs::write(&file, CUT_FILE_BYTES).expect("file");
        let path = file.to_str().expect("utf8").to_owned();
        let pinned = hylla_work::pin_file(
            self.work,
            settings,
            folder.to_str().expect("utf8"),
            &path,
            None,
            None,
        )
        .await
        .expect("pinned by its bytes");
        let link = hylla_work::NewLink {
            key: "f".into(),
            target: hylla_work::NewLinkTarget::File {
                pinned: Box::new(pinned),
                lines: None,
            },
        };
        (project, path, link)
    }

    /// Links a real file to the card, as [`Self::file_link`] makes it.
    async fn link_a_file(&self, rig: &Rig, key: &str) -> (tempfile::TempDir, String) {
        let (project, path, link) = self.file_link(rig).await;
        self.link_all(rig, key, vec![link]).await;
        let id = self.work.id_for(WorkNodeKind::Card, key).expect("card id");
        assert_eq!(
            self.work.attachments_of(&id).await.expect("files").len(),
            1,
            "the link attached the file: wrong route otherwise"
        );
        (project, path)
    }

    /// Links `key` to the card `target`, and to nothing else.
    async fn link_a_card(&self, rig: &Rig, key: &str, target: &NodeId) {
        self.link_all(rig, key, vec![card_link(target)]).await;
    }

    async fn cut_the_links(&self, key: &str) {
        self.set_links(key, hylla_work::ItemLinks::none()).await;
    }

    async fn link_then_cut_a_file(&self, rig: &Rig, key: &str) {
        let _project = self.link_a_file(rig, key).await;
        self.cut_the_links(key).await;
    }
}

fn card_link(target: &NodeId) -> hylla_work::NewLink {
    hylla_work::NewLink {
        key: "c".into(),
        target: hylla_work::NewLinkTarget::Card(target.clone()),
    }
}

async fn read_history(server: &HyllaServer, key: &str) -> CardHistoryOutput {
    server
        .run_card_history(CardHistoryParams {
            card_key: key.into(),
        })
        .await
        .expect("orch reads history")
}

fn columns_and_bodies(reply: &CardHistoryOutput) -> Vec<(Option<String>, String)> {
    reply
        .versions
        .iter()
        .map(|version| (version.column.clone(), version.body.clone()))
        .collect()
}

fn in_column(column: &str, body: &str) -> (Option<String>, String) {
    (Some(column.to_owned()), body.to_owned())
}

/// The control: no private column ever, so every version reads, and a reader
/// that hid old versions in general could not pass the tests below.
#[tokio::test]
async fn history_control_card_never_private_shows_every_version() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    {
        let person = Person::of(&rig);
        person.born_in("open", "backlog", "first text").await;
        person.edit("open", "second text").await;
    }
    let reply = read_history(&server, "open").await;
    assert_eq!(
        columns_and_bodies(&reply),
        [
            in_column("backlog", "first text"),
            in_column("backlog", "second text")
        ]
    );
    assert_eq!(reply.withheld, 0);
}

/// Born in Drafts as A, edited to B, sent. B is the card as sent, which an agent
/// reads (DL-574 item 3). A was never sent: reading it is the leak.
#[tokio::test]
async fn history_a_text_replaced_before_sending_is_not_shown() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    {
        let person = Person::of(&rig);
        person.born_in("draft", "drafts", "text A never sent").await;
        person.edit("draft", "text B as sent").await;
        person.move_to("draft", "ready").await;
    }
    let reply = read_history(&server, "draft").await;
    assert_eq!(
        columns_and_bodies(&reply),
        [in_column("ready", "text B as sent")]
    );
    assert_eq!(reply.withheld, 2);
}

/// A while public, B and C while private, sent back. A and C were sent; B was not.
/// This separates withholding private versions from hiding everything old.
#[tokio::test]
async fn history_a_round_trip_shows_what_was_public_and_what_was_sent() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    {
        let person = Person::of(&rig);
        person.born_in("trip", "ready", "text A public").await;
        person.move_to("trip", "drafts").await;
        person.edit("trip", "text B private").await;
        person.edit("trip", "text C as sent").await;
        person.move_to("trip", "ready").await;
    }
    let reply = read_history(&server, "trip").await;
    assert_eq!(
        columns_and_bodies(&reply),
        [
            in_column("ready", "text A public"),
            in_column("ready", "text C as sent")
        ]
    );
    assert_eq!(reply.withheld, 3);
}

/// A filter on the text alone would still return a title edited while private.
#[tokio::test]
async fn history_a_title_replaced_before_sending_is_not_shown() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person
        .made("titled", "first title", "drafts", "text", &["watcher"])
        .await;
    person.rename("titled", "middle title").await;
    person.rename("titled", "title as sent").await;
    person.move_to("titled", "ready").await;
    let reply = read_history(&server, "titled").await;
    let titles: Vec<Option<&str>> = reply
        .versions
        .iter()
        .map(|version| version.title.as_deref())
        .collect();
    assert_eq!(titles, [Some("title as sent")]);
    assert_eq!(reply.withheld, 3);
}

/// Everything returned is a visible version's own, its boundary writes included:
/// those are the moves', which agents read anyway. Of a withheld one, not its id,
/// its column's name or its text comes back. The private text is replaced before
/// sending, because text still on the card when sent is rightly shown.
#[tokio::test]
async fn history_reply_holds_nothing_of_a_withheld_version() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    {
        let person = Person::of(&rig);
        person.born_in("trip", "ready", "text A public").await;
        person.move_to("trip", "drafts").await;
        person.edit("trip", "text B private").await;
        person.edit("trip", "text C as sent").await;
        person.move_to("trip", "ready").await;
    }
    let id = rig
        .witness
        .id_for(WorkNodeKind::Card, "trip")
        .expect("card id");
    let (shown, hidden): (Vec<_>, Vec<_>) = rig
        .witness
        .history(&id)
        .await
        .expect("stored versions")
        .into_iter()
        .partition(|v| v.node.column.as_deref() == Some("ready"));
    let reply = read_history(&server, "trip").await;
    let wanted: Vec<(String, i64, Option<i64>)> = shown
        .iter()
        .map(|v| {
            (
                v.node.uuid.to_string(),
                write_number(v.window.version_start),
                v.window.version_end.map(write_number),
            )
        })
        .collect();
    let got: Vec<(String, i64, Option<i64>)> = reply
        .versions
        .iter()
        .map(|v| (v.version.clone(), v.written_seq, v.replaced_seq))
        .collect();
    assert_eq!(got, wanted);
    assert_eq!(hidden.len(), 3, "the route under test hid three versions");
    assert!(
        hidden
            .iter()
            .all(|v| v.node.column.as_deref() == Some("drafts")),
        "the fixture hid only versions in drafts"
    );
    assert!(
        hidden.iter().any(|v| v.node.body == "text B private"),
        "the fixture wrote the text this denies"
    );
    assert_eq!(reply.withheld, hidden.len());
    let on_the_wire = serde_json::to_value(&reply).expect("json");
    assert_eq!(on_the_wire["withheld"], serde_json::json!(hidden.len()));
    let json = on_the_wire.to_string();
    assert!(
        json.contains("text C as sent"),
        "the sent text reads: {json}"
    );
    for version in &hidden {
        let uuid = version.node.uuid.to_string();
        assert!(!json.contains(&uuid), "{uuid} in {json}");
    }
    assert!(!json.contains("text B private"), "{json}");
    assert!(!json.contains("drafts"), "{json}");
}

/// With no settings.db no column reads as private, so answering would show every
/// version and say none was withheld. Only this route refuses: the card read
/// on the same serve still answers, and a serve with settings reads the history.
#[tokio::test]
async fn history_with_no_settings_db_refuses_and_returns_no_version() {
    let mut rig = Rig::new().await;
    let server = rig.server_without_settings().await;
    let read = server
        .run_card_history(CardHistoryParams {
            card_key: KEY.into(),
        })
        .await;
    assert!(
        matches!(
            &read,
            Err(CardToolError::SettingsNotConfigured { tool }) if *tool == "hylla_card_history"
        ),
        "{read:?}"
    );
    assert_eq!(card_read(&server, KEY).await.card_id, KEY);
    let wired = read_history(&rig.rival().await, KEY).await;
    assert_eq!(wired.versions.len(), 1);
    assert_eq!(wired.withheld, 0);
}

/// A card born in `secret`, edited there while private, then sent to Ready.
async fn sent_from_private_secret(rig: &Rig, key: &str) {
    let person = Person::of(rig);
    person.born_in(key, "secret", "text A").await;
    rig.make_private("secret", true).await;
    person.edit(key, "text B").await;
    person.move_to(key, "ready").await;
}

/// Accepted limit (p-an1 on the card, pending the developer's answer to its open
/// question): privacy is the flag read now, so making a column public shows the
/// versions written while it was private.
#[tokio::test]
async fn history_limit_private_column_made_public_shows_its_old_versions() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    sent_from_private_secret(&rig, "opened").await;
    let before = read_history(&server, "opened").await;
    assert_eq!(
        columns_and_bodies(&before),
        [in_column("ready", "text B")],
        "the column hid them while private"
    );
    assert_eq!(before.withheld, 2);
    rig.make_private("secret", false).await;
    let reply = read_history(&server, "opened").await;
    assert_eq!(
        columns_and_bodies(&reply),
        [
            in_column("secret", "text A"),
            in_column("secret", "text B"),
            in_column("ready", "text B")
        ]
    );
    assert_eq!(reply.withheld, 0);
}

/// Accepted limit (p-an1 on the card): the flag read now also reaches back, so a
/// column made private after a card left it hides versions agents could read.
#[tokio::test]
async fn history_limit_public_column_made_private_after_the_card_left_hides_its_old_versions() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    {
        let person = Person::of(&rig);
        person.born_in("left", "secret", "text A").await;
        person.edit("left", "text B").await;
        person.move_to("left", "ready").await;
    }
    let before = read_history(&server, "left").await;
    assert_eq!(before.versions.len(), 3, "all three read while public");
    assert_eq!(before.withheld, 0);
    rig.make_private("secret", true).await;
    let reply = read_history(&server, "left").await;
    assert_eq!(columns_and_bodies(&reply), [in_column("ready", "text B")]);
    assert_eq!(reply.withheld, 2);
}

/// Not ruled, and awaiting the developer's answer on the card's open question:
/// removing a private column leaves no flag to read, so its old versions pass and
/// the reply says none was withheld, with no re-add needed.
#[tokio::test]
async fn history_limit_awaiting_answer_removed_private_column_shows_its_old_versions() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    sent_from_private_secret(&rig, "removed").await;
    let before = read_history(&server, "removed").await;
    assert_eq!(
        before.withheld, 2,
        "the column hid them before it was removed"
    );
    Person::of(&rig)
        .board
        .remove_column("secret", &Person::me())
        .await
        .expect("the person removes the emptied column");
    let columns = hylla_work::board_columns(&rig.witness_settings)
        .await
        .expect("columns");
    assert!(columns.get("secret").is_err(), "no re-add: it is gone");
    let reply = read_history(&server, "removed").await;
    assert_eq!(
        columns_and_bodies(&reply),
        [
            in_column("secret", "text A"),
            in_column("secret", "text B"),
            in_column("ready", "text B")
        ]
    );
    assert_eq!(reply.withheld, 0);
}

/// The control beside the filter: a card private now reads as no card at all,
/// so the count never tells an agent such a card exists.
#[tokio::test]
async fn history_control_card_private_now_reads_as_not_found() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    {
        let person = Person::of(&rig);
        person.born_in("hidden", "ready", "text").await;
        person.move_to("hidden", "drafts").await;
    }
    let read = server
        .run_card_history(CardHistoryParams {
            card_key: "hidden".into(),
        })
        .await;
    assert!(
        matches!(&read, Err(CardToolError::CardNotFound { .. })),
        "{read:?}"
    );
}

/// The policy must be read after the rows. The row that tells the orders apart is
/// the move into `secret`, stored while the column was public: a policy read
/// before the seam still calls that row public and shows it. The rows are read
/// before the seam, so the edit made in it is in no reply under either order, and
/// `withheld` counts only the move.
#[tokio::test]
async fn history_sight_read_after_the_rows_withholds_a_column_turned_private_meanwhile() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person.born_in("seam", "ready", "text while public").await;
    person.move_to("seam", "secret").await;
    let reply = server
        .card_history_between_reads(
            CardHistoryParams {
                card_key: "seam".into(),
            },
            || async {
                rig.make_private("secret", true).await;
                person.edit("seam", "text once private").await;
            },
        )
        .await
        .expect("the card was public when it was asked for");
    assert_eq!(
        columns_and_bodies(&reply),
        [in_column("ready", "text while public")]
    );
    assert_eq!(reply.withheld, 1);
}

/// A pinned agent has no history route at all, so orch is the reader to test.
#[tokio::test]
async fn history_is_refused_to_a_pinned_agent() {
    let mut rig = Rig::new().await;
    let server = rig.server(Some(agent_pin())).await;
    let read = server
        .run_card_history(CardHistoryParams {
            card_key: KEY.into(),
        })
        .await;
    assert!(
        matches!(
            &read,
            Err(CardToolError::OrchOnly { tool, pinned })
                if *tool == "hylla_card_history" && pinned.as_str() == KEY
        ),
        "{read:?}"
    );
}

/// A comment still on the card when it is sent is part of what was sent, unlike
/// text replaced first, so the thread reads keep it.
#[tokio::test]
async fn history_control_thread_reads_keep_a_comment_written_while_private() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let comment = {
        let person = Person::of(&rig);
        person.born_in("thread", "drafts", "card text").await;
        let id = person
            .work
            .id_for(WorkNodeKind::Card, "thread")
            .expect("card id");
        let item = person
            .work
            .create(
                hylla_work::NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "private-era-comment".into(),
                    author: Person::me(),
                    body: "comment while private".into(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::On, id)],
            )
            .await
            .expect("comment");
        person.move_to("thread", "ready").await;
        item.id
    };
    let read = server
        .run_card_get(CardGetParams {
            card_id: "thread".into(),
            include_threads: None,
        })
        .await
        .expect("orch reads the card");
    let wanted = comment.to_string();
    let on_card = read
        .comments
        .iter()
        .find(|entry| entry.node_id == wanted)
        .expect("the comment on the card read");
    assert_eq!(on_card.body, "comment while private");
    let entry = server
        .run_board_entry_get(BoardEntryGetParams { entry_id: wanted })
        .await
        .expect("the comment by its id");
    assert_eq!(entry.entry.entry.body, "comment while private");
}

const OLD_TITLE: &str = "Zanzibaroldname";
const MIDDLE_TITLE: &str = "Quokkamiddlename";
const SENT_TITLE: &str = "Sentfinalname";
const DROPPED: &str = "droppedzebra";
const BRIEFLY_ADDED: &str = "briefquokka";
const KEPT: &str = "keptotter";
const CUT_FILE: &str = "cutfilezebra.md";
const CUT_FILE_WORD: &str = "cutfilezebra";
const CUT_FILE_BYTES: &[u8] = b"line 1\n";
const CUT_FILE_SHA256: &str = "39d031a6c1c196352ec2aea7fb3dc91ff031888b841d140bc400baa403f2d4de";
const EDITED_THE_TITLE: &str = "Edited the title.";
const EDITED_TITLE_AND_TEXT: &str = "Edited the title and the text.";
const EDITED_THE_LINKS: &str = "Edited the links.";
const CHANGED_WHO: &str = "Changed who it goes to.";
const CHANGED_FILES: &str = "Changed its files.";

/// The ids of `key`'s thread lines recording a change `of` picks.
async fn lines_of(rig: &Rig, key: &str, of: impl Fn(&BoardChange) -> bool) -> Vec<NodeId> {
    let id = rig
        .witness
        .id_for(WorkNodeKind::Card, key)
        .expect("card id");
    let head = rig.witness.head().await.expect("head");
    head.sources_into(&id, WorkEdgeKind::On)
        .into_iter()
        .filter(|line| {
            head.node(line)
                .expect("line")
                .change
                .as_ref()
                .is_some_and(&of)
        })
        .collect()
}

fn title_edit(change: &BoardChange) -> bool {
    matches!(change, BoardChange::Edited { title: true, .. })
}

fn title_and_text_edit(change: &BoardChange) -> bool {
    matches!(
        change,
        BoardChange::Edited {
            title: true,
            body: true
        }
    )
}

/// What a line recording both changes carries, whatever its words say.
fn title_and_text_change() -> Option<serde_json::Value> {
    Some(serde_json::json!({"action": "edited", "title": true, "body": true}))
}

fn recipients_edit(change: &BoardChange) -> bool {
    matches!(change, BoardChange::Recipients { .. })
}

fn links_edit(change: &BoardChange) -> bool {
    matches!(
        change,
        BoardChange::Edited {
            title: false,
            body: false
        }
    )
}

async fn card_read(server: &HyllaServer, key: &str) -> CardDto {
    server
        .run_card_get(CardGetParams {
            card_id: key.into(),
            include_threads: None,
        })
        .await
        .expect("an agent reads the sent card")
}

async fn entry_read(server: &HyllaServer, line: &NodeId) -> BoardEntryOutput {
    server
        .run_board_entry_get(BoardEntryGetParams {
            entry_id: line.to_string(),
        })
        .await
        .expect("an agent reads the line")
}

/// One line's words and recorded change, as `hylla_card_get` and
/// `hylla_board_entry_get` both return them.
async fn line_read(
    server: &HyllaServer,
    key: &str,
    line: &NodeId,
) -> (String, Option<serde_json::Value>) {
    let wanted = line.to_string();
    let card = card_read(server, key).await;
    let on_card = card
        .comments
        .iter()
        .find(|entry| entry.node_id == wanted)
        .unwrap_or_else(|| panic!("{wanted} is not on the card read"));
    let by_id = entry_read(server, line).await.entry.entry;
    assert_eq!(
        (&on_card.body, &on_card.change),
        (&by_id.body, &by_id.change),
        "the two routes read one line"
    );
    (by_id.body, by_id.change)
}

/// All an agent reads of the card and of `lines`, whatever field it lands in.
async fn agent_reads(server: &HyllaServer, key: &str, lines: &[NodeId]) -> String {
    let mut all = serde_json::to_string(&card_read(server, key).await).expect("json");
    for line in lines {
        all.push_str(&serde_json::to_string(&entry_read(server, line).await).expect("json"));
    }
    all
}

async fn search(server: &HyllaServer, word: &str) -> crate::tools::board_search::BoardSearchOutput {
    server
        .run_board_search(crate::tools::board_search::BoardSearchParams {
            query: Some(word.into()),
            ..Default::default()
        })
        .await
        .expect("an agent searches")
}

/// The nodes on `key` a search for `word` matched, with the field each matched in.
async fn search_hits(server: &HyllaServer, key: &str, word: &str) -> Vec<(String, String)> {
    search(server, word)
        .await
        .cards
        .into_iter()
        .filter(|card| card.card_id == key)
        .flat_map(|card| card.reasons)
        .map(|reason| (reason.node_id, reason.field))
        .collect()
}

/// Fixture check: a red below means the write kept what a private column hid,
/// never that Drafts stopped being private.
async fn assert_drafts_private(rig: &Rig) {
    let columns = hylla_work::board_columns(&rig.witness_settings)
        .await
        .expect("columns");
    assert!(
        columns.is_private("drafts"),
        "the fixture needs private Drafts"
    );
}

/// Every title the card held in Drafts was never sent, so no rename line says one.
#[tokio::test]
async fn private_era_rename_lines_hold_no_title() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("named", OLD_TITLE, "drafts", "text", &[KEPT])
        .await;
    person.rename("named", MIDDLE_TITLE).await;
    person.rename("named", SENT_TITLE).await;
    person.move_to("named", "ready").await;
    let lines = lines_of(&rig, "named", title_edit).await;
    assert_eq!(
        lines.len(),
        2,
        "the route under test wrote two rename lines"
    );
    for line in &lines {
        let (body, _) = line_read(&server, "named", line).await;
        assert_eq!(body, EDITED_THE_TITLE);
    }
    let all = agent_reads(&server, "named", &lines).await;
    assert!(
        all.contains(SENT_TITLE),
        "the sent card keeps its text: {all}"
    );
    assert!(!all.contains(OLD_TITLE), "{all}");
    assert!(!all.contains(MIDDLE_TITLE), "{all}");
}

/// Renaming and editing in one write takes the same care, for the title it
/// replaces and for a title it set and a later write replaced. p-an1 ruled this
/// line's fixed words.
#[tokio::test]
async fn private_era_rename_with_text_line_holds_no_title() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("both", OLD_TITLE, "drafts", "text", &[KEPT])
        .await;
    person
        .rename_with_text("both", MIDDLE_TITLE, "middle text")
        .await;
    person
        .rename_with_text("both", SENT_TITLE, "sent text")
        .await;
    person.move_to("both", "ready").await;
    let lines = lines_of(&rig, "both", title_and_text_edit).await;
    assert_eq!(lines.len(), 2, "the route under test wrote two lines");
    for line in &lines {
        let (body, change) = line_read(&server, "both", line).await;
        assert_eq!(body, EDITED_TITLE_AND_TEXT);
        assert_eq!(change, title_and_text_change());
    }
    let all = agent_reads(&server, "both", &lines).await;
    assert!(
        all.contains(SENT_TITLE),
        "the sent card keeps its text: {all}"
    );
    assert!(!all.contains(OLD_TITLE), "{all}");
    assert!(!all.contains(MIDDLE_TITLE), "{all}");
}

/// The private branch must not be keyed on Drafts or on the column's past, nor
/// write fixed words on every column: the same column writes them while its policy
/// says private, and names the titles once the policy says public.
#[tokio::test]
async fn private_era_rename_with_text_line_follows_the_policy_read_at_that_write() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person
        .made("flip", OLD_TITLE, "secret", "text", &[KEPT])
        .await;
    rig.make_private("secret", true).await;
    person
        .rename_with_text("flip", MIDDLE_TITLE, "middle text")
        .await;
    rig.make_private("secret", false).await;
    person
        .rename_with_text("flip", SENT_TITLE, "sent text")
        .await;
    let lines = lines_of(&rig, "flip", title_and_text_edit).await;
    let mut bodies = Vec::new();
    for line in &lines {
        let (body, change) = line_read(&server, "flip", line).await;
        assert_eq!(change, title_and_text_change());
        bodies.push(body);
    }
    bodies.sort();
    assert_eq!(
        bodies,
        [
            EDITED_TITLE_AND_TEXT.to_owned(),
            format!("Renamed from “{MIDDLE_TITLE}” to “{SENT_TITLE}” and edited the text."),
        ]
    );
}

#[tokio::test]
async fn private_era_control_public_rename_with_text_line_still_names_the_titles() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person
        .made("open", OLD_TITLE, "ready", "text", &[KEPT])
        .await;
    person
        .rename_with_text("open", SENT_TITLE, "sent text")
        .await;
    let lines = lines_of(&rig, "open", title_and_text_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one line: {lines:?}");
    };
    let (body, change) = line_read(&server, "open", line).await;
    assert_eq!(
        body,
        format!("Renamed from “{OLD_TITLE}” to “{SENT_TITLE}” and edited the text.")
    );
    assert_eq!(change, title_and_text_change());
}

/// The private branch must not be keyed on Drafts or on the column's past: the
/// same column writes fixed words while its policy says private, and names once
/// the policy says public.
#[tokio::test]
async fn private_era_rename_line_follows_the_policy_read_at_that_write() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person
        .made("flip", OLD_TITLE, "secret", "text", &[KEPT])
        .await;
    rig.make_private("secret", true).await;
    person.rename("flip", MIDDLE_TITLE).await;
    rig.make_private("secret", false).await;
    person.rename("flip", SENT_TITLE).await;
    let lines = lines_of(&rig, "flip", title_edit).await;
    let mut bodies = Vec::new();
    for line in &lines {
        bodies.push(line_read(&server, "flip", line).await.0);
    }
    bodies.sort();
    assert_eq!(
        bodies,
        [
            EDITED_THE_TITLE.to_owned(),
            format!("Renamed from “{MIDDLE_TITLE}” to “{SENT_TITLE}”."),
        ]
    );
}

#[tokio::test]
async fn private_era_control_public_rename_line_still_names_the_titles() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person
        .made("open", OLD_TITLE, "ready", "text", &[KEPT])
        .await;
    person.rename("open", SENT_TITLE).await;
    let lines = lines_of(&rig, "open", title_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one rename line: {lines:?}");
    };
    let (body, _) = line_read(&server, "open", line).await;
    assert_eq!(
        body,
        format!("Renamed from “{OLD_TITLE}” to “{SENT_TITLE}”.")
    );
}

#[tokio::test]
async fn private_era_search_finds_no_replaced_title() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("named", OLD_TITLE, "drafts", "text", &[KEPT])
        .await;
    person.rename("named", SENT_TITLE).await;
    person.move_to("named", "ready").await;
    let lines = lines_of(&rig, "named", title_edit).await;
    assert_eq!(lines.len(), 1, "the route under test wrote one line");
    let sent = search_hits(&server, "named", SENT_TITLE).await;
    assert!(
        sent.iter().any(|(_, field)| field == "title"),
        "search reaches the sent card: {sent:?}"
    );
    let old = search_hits(&server, "named", OLD_TITLE).await;
    assert!(old.is_empty(), "{old:?}");
}

#[tokio::test]
async fn private_era_control_public_search_finds_the_replaced_title_on_its_line() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person
        .made("open", OLD_TITLE, "ready", "text", &[KEPT])
        .await;
    person.rename("open", SENT_TITLE).await;
    let lines = lines_of(&rig, "open", title_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one rename line: {lines:?}");
    };
    assert_eq!(
        search_hits(&server, "open", OLD_TITLE).await,
        [(line.to_string(), "comment".to_owned())]
    );
}

/// Who was picked and dropped in Drafts was never sent. The line's recorded
/// change carries the names as well as its words, so the whole read is checked.
#[tokio::test]
async fn private_era_recipient_lines_hold_no_name() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("picked", "Picked", "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("picked", &[KEPT, BRIEFLY_ADDED]).await;
    person.send_to("picked", &[KEPT]).await;
    person.move_to("picked", "ready").await;
    let lines = lines_of(&rig, "picked", recipients_edit).await;
    assert_eq!(lines.len(), 2, "the route under test wrote two lines");
    for line in &lines {
        let (body, _) = line_read(&server, "picked", line).await;
        assert_eq!(body, CHANGED_WHO);
    }
    let all = agent_reads(&server, "picked", &lines).await;
    assert!(
        all.contains(KEPT),
        "the sent card names who it went to: {all}"
    );
    assert!(!all.contains(DROPPED), "{all}");
    assert!(!all.contains(BRIEFLY_ADDED), "{all}");
}

/// The private branch must not be keyed on Drafts or on the column's past: the
/// same column writes fixed words while its policy says private, and names once
/// the policy says public.
#[tokio::test]
async fn private_era_recipient_line_follows_the_policy_read_at_that_write() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person
        .made(
            "flip",
            "Flip",
            "secret",
            "text",
            &[DROPPED, BRIEFLY_ADDED, KEPT],
        )
        .await;
    rig.make_private("secret", true).await;
    person.send_to("flip", &[BRIEFLY_ADDED, KEPT]).await;
    rig.make_private("secret", false).await;
    person.send_to("flip", &[KEPT]).await;
    let lines = lines_of(&rig, "flip", recipients_edit).await;
    let mut bodies = Vec::new();
    for line in &lines {
        bodies.push(line_read(&server, "flip", line).await.0);
    }
    bodies.sort();
    assert_eq!(
        bodies,
        [CHANGED_WHO.to_owned(), format!("Removed {BRIEFLY_ADDED}.")]
    );
}

#[tokio::test]
async fn private_era_control_public_recipient_line_still_names_them() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person
        .made("open", "Open", "ready", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("open", &[KEPT]).await;
    let lines = lines_of(&rig, "open", recipients_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one recipients line: {lines:?}");
    };
    let (body, change) = line_read(&server, "open", line).await;
    assert_eq!(body, format!("Removed {DROPPED}."));
    assert_eq!(
        change,
        Some(serde_json::json!({"action": "recipients", "removed": [DROPPED]}))
    );
}

#[tokio::test]
async fn private_era_search_finds_no_dropped_recipient() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("picked", "Picked", "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("picked", &[KEPT]).await;
    person.move_to("picked", "ready").await;
    let lines = lines_of(&rig, "picked", recipients_edit).await;
    assert_eq!(lines.len(), 1, "the route under test wrote one line");
    let sent = search_hits(&server, "picked", "Picked").await;
    assert!(
        sent.iter().any(|(_, field)| field == "title"),
        "search reaches the sent card: {sent:?}"
    );
    let dropped = search_hits(&server, "picked", DROPPED).await;
    assert!(dropped.is_empty(), "{dropped:?}");
}

#[tokio::test]
async fn private_era_control_public_search_finds_the_dropped_recipient_on_its_line() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person
        .made("open", "Open", "ready", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("open", &[KEPT]).await;
    let lines = lines_of(&rig, "open", recipients_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one recipients line: {lines:?}");
    };
    assert_eq!(
        search_hits(&server, "open", DROPPED).await,
        [(line.to_string(), "comment".to_owned())]
    );
}

/// The lines a file's link and its cut write, whose words are ruled.
#[tokio::test]
async fn private_era_file_lines_say_only_that_files_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("filed", "Filed", "drafts", "text", &[KEPT])
        .await;
    person.link_then_cut_a_file(&rig, "filed").await;
    person.move_to("filed", "ready").await;
    let lines = lines_of(&rig, "filed", links_edit).await;
    assert_eq!(lines.len(), 2, "the route under test wrote two lines");
    for line in &lines {
        let (body, _) = line_read(&server, "filed", line).await;
        assert_eq!(body, CHANGED_FILES);
    }
}

/// A link to another card changes no file, so the file words would be false on
/// its line. It names no title either, so the links words hide nothing.
#[tokio::test]
async fn private_era_card_link_line_says_the_links_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("linked-to", "Linked to", "ready", "text", &[KEPT])
        .await;
    let target = person.card("linked-to").await.id;
    person
        .made("linking", "Linking", "drafts", "text", &[KEPT])
        .await;
    person.link_a_card(&rig, "linking", &target).await;
    person.move_to("linking", "ready").await;
    let lines = lines_of(&rig, "linking", links_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one links line: {lines:?}");
    };
    let (body, _) = line_read(&server, "linking", line).await;
    assert_eq!(body, EDITED_THE_LINKS);
    let card = card_read(&server, "linking").await;
    assert_eq!(
        card.links,
        [LinkDto {
            key: "c".into(),
            target: LinkTargetDto::Card {
                card_id: "linked-to".into(),
                node_id: target.to_string(),
            },
        }],
        "the edit touched only a card link"
    );
    assert!(card.attachments.is_empty(), "{:?}", card.attachments);
}

/// The one links line `key` has beyond `before`: the line of the write between.
async fn new_links_line(rig: &Rig, key: &str, before: &[NodeId]) -> NodeId {
    let lines: Vec<NodeId> = lines_of(rig, key, links_edit)
        .await
        .into_iter()
        .filter(|line| !before.contains(line))
        .collect();
    let [line] = lines.as_slice() else {
        panic!("one new links line: {lines:?}");
    };
    line.clone()
}

/// What `key`'s card read says it links, by key, so a test need not rest on the
/// order a link was written in.
async fn links_by_key(server: &HyllaServer, key: &str) -> Vec<LinkDto> {
    let mut links = card_read(server, key).await.links;
    links.sort_by(|a, b| a.key.cmp(&b.key));
    links
}

fn card_link_dto(key: &str, target: &NodeId) -> LinkDto {
    LinkDto {
        key: "c".into(),
        target: LinkTargetDto::Card {
            card_id: key.into(),
            node_id: target.to_string(),
        },
    }
}

fn file_link_dto(attachment: &NodeId) -> LinkDto {
    LinkDto {
        key: "f".into(),
        target: LinkTargetDto::File {
            attachment_id: attachment.to_string(),
            lines: None,
        },
    }
}

/// A public card to link to, and the private card `key` that will.
async fn private_card_and_target(person: &Person<'_>, key: &str) -> NodeId {
    person
        .made("linked-to", "Linked to", "ready", "text", &[KEPT])
        .await;
    person.made(key, "Linking", "drafts", "text", &[KEPT]).await;
    person.card("linked-to").await.id
}

/// Neither write touches a file, so neither line may say one changed, and the cut
/// has no file to name as its reason.
#[tokio::test]
async fn private_era_card_link_and_its_cut_both_say_the_links_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    let target = private_card_and_target(&person, "linking").await;
    person.link_a_card(&rig, "linking", &target).await;
    let linked = lines_of(&rig, "linking", links_edit).await;
    person.cut_the_links("linking").await;
    let cut = new_links_line(&rig, "linking", &linked).await;
    person.move_to("linking", "ready").await;
    let [link] = linked.as_slice() else {
        panic!("one links line: {linked:?}");
    };
    assert_eq!(
        line_read(&server, "linking", link).await.0,
        EDITED_THE_LINKS
    );
    assert_eq!(
        line_read(&server, "linking", &cut).await.0,
        EDITED_THE_LINKS
    );
    let card = card_read(&server, "linking").await;
    assert!(card.links.is_empty(), "the link was cut: {:?}", card.links);
    assert!(card.attachments.is_empty(), "{:?}", card.attachments);
}

/// A write that lists a file already attached changes no file, so a fix asking only
/// whether the new list holds a file link says the wrong words on this line.
#[tokio::test]
async fn private_era_keeping_a_file_and_adding_a_card_link_says_the_links_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    let target = private_card_and_target(&person, "kept").await;
    let (_project, _path, file) = person.file_link(&rig).await;
    person.link_all(&rig, "kept", vec![file.clone()]).await;
    let before = lines_of(&rig, "kept", links_edit).await;
    person
        .link_all(&rig, "kept", vec![file, card_link(&target)])
        .await;
    let line = new_links_line(&rig, "kept", &before).await;
    person.move_to("kept", "ready").await;
    assert_eq!(line_read(&server, "kept", &line).await.0, EDITED_THE_LINKS);
    let (row, _) = the_one_file(&rig, &server, "kept").await;
    assert_eq!(
        links_by_key(&server, "kept").await,
        [card_link_dto("linked-to", &target), file_link_dto(&row)],
        "the file stayed, and the card link joined it"
    );
}

/// A write that keeps a card link still cuts a file, so a fix asking only whether a
/// file link remains, or whether any link remains, says the wrong words here.
#[tokio::test]
async fn private_era_cutting_a_file_while_a_card_link_stays_says_files_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    let target = private_card_and_target(&person, "cut").await;
    let (_project, _path, file) = person.file_link(&rig).await;
    person
        .link_all(&rig, "cut", vec![file, card_link(&target)])
        .await;
    let before = lines_of(&rig, "cut", links_edit).await;
    person.link_all(&rig, "cut", vec![card_link(&target)]).await;
    let line = new_links_line(&rig, "cut", &before).await;
    person.move_to("cut", "ready").await;
    assert_eq!(line_read(&server, "cut", &line).await.0, CHANGED_FILES);
    assert_eq!(
        links_by_key(&server, "cut").await,
        [card_link_dto("linked-to", &target)],
        "only the file link went"
    );
}

/// One write adding both changes a file, so the file words win over the links words.
#[tokio::test]
async fn private_era_adding_a_card_and_a_file_together_says_files_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    let target = private_card_and_target(&person, "both").await;
    let (_project, _path, file) = person.file_link(&rig).await;
    person
        .link_all(&rig, "both", vec![card_link(&target), file])
        .await;
    let line = new_links_line(&rig, "both", &[]).await;
    person.move_to("both", "ready").await;
    assert_eq!(line_read(&server, "both", &line).await.0, CHANGED_FILES);
    let (row, _) = the_one_file(&rig, &server, "both").await;
    assert_eq!(
        links_by_key(&server, "both").await,
        [card_link_dto("linked-to", &target), file_link_dto(&row)],
    );
}

/// The one file link, alone on its card, apart from the link-then-cut pair above.
#[tokio::test]
async fn private_era_file_link_line_says_only_that_files_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("filed", "Filed", "drafts", "text", &[KEPT])
        .await;
    let _project = person.link_a_file(&rig, "filed").await;
    person.move_to("filed", "ready").await;
    let lines = lines_of(&rig, "filed", links_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one links line: {lines:?}");
    };
    let (body, _) = line_read(&server, "filed", line).await;
    assert_eq!(body, CHANGED_FILES);
}

/// The private branch must not be keyed on Drafts or on the column's past: the
/// file link written while `secret` is private says fixed words, and the cut
/// written once it is public keeps the public line's words.
#[tokio::test]
async fn private_era_file_line_follows_the_policy_read_at_that_write() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person.made("flip", "Flip", "secret", "text", &[KEPT]).await;
    rig.make_private("secret", true).await;
    let _project = person.link_a_file(&rig, "flip").await;
    rig.make_private("secret", false).await;
    person.cut_the_links("flip").await;
    let lines = lines_of(&rig, "flip", links_edit).await;
    let mut bodies = Vec::new();
    for line in &lines {
        bodies.push(line_read(&server, "flip", line).await.0);
    }
    bodies.sort();
    assert_eq!(bodies, [CHANGED_FILES, EDITED_THE_LINKS]);
}

/// The stored row of the one file on `key`, and its card read's entry.
async fn the_one_file(rig: &Rig, server: &HyllaServer, key: &str) -> (NodeId, AttachmentDto) {
    let id = rig
        .witness
        .id_for(WorkNodeKind::Card, key)
        .expect("card id");
    let stored = rig.witness.attachments_of(&id).await.expect("files");
    let [row] = stored.as_slice() else {
        panic!("one stored file: {stored:?}");
    };
    let card = card_read(server, key).await;
    let [file] = card.attachments.as_slice() else {
        panic!("one file on the card: {:?}", card.attachments);
    };
    (row.id.clone(), file.clone())
}

/// Pins a real leak, as p-an1 ruled on card
/// attachment-cut-in-drafts-reaches-agents-2026-10-31: pinning it is not the fix.
/// The fixed line words do not reach the attachment row, and cutting a link leaves
/// that row, so a file cut in Drafts reaches an agent on the sent card's read with
/// every field below. Only the link goes. This fails loud when that card's fix lands.
#[tokio::test]
async fn attachment_cut_in_drafts_reaches_agents_card_read_limit() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("filed", "Filed", "drafts", "text", &[KEPT])
        .await;
    let (_project, path) = person.link_a_file(&rig, "filed").await;
    person.cut_the_links("filed").await;
    person.move_to("filed", "ready").await;
    let (row, file) = the_one_file(&rig, &server, "filed").await;
    assert_eq!(file.attachment_id, row.to_string());
    assert_eq!(file.file_name, CUT_FILE);
    assert_eq!(file.path, path);
    assert_eq!(file.sha256, CUT_FILE_SHA256);
    assert_eq!(file.pin, Some(AttachmentPinDto::Content));
    assert_eq!(file.size, CUT_FILE_BYTES.len() as u64);
    assert_eq!(file.media_type, "text/markdown");
    assert_eq!(file.author, "developer");
    assert!(file.copy_of.is_none(), "{:?}", file.copy_of);
    let card = card_read(&server, "filed").await;
    assert!(card.links.is_empty(), "the link was cut: {:?}", card.links);
}

/// Pins the same real leak on search, as p-an1 ruled on card
/// attachment-cut-in-drafts-reaches-agents-2026-10-31: pinning it is not the fix.
/// A file cut in Drafts is found by its name, on the attachment's own node, while
/// the sent card stays searchable by title. This fails loud when that card's fix
/// lands.
#[tokio::test]
async fn attachment_cut_in_drafts_reaches_agents_search_limit() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("filed", "Filed", "drafts", "text", &[KEPT])
        .await;
    person.link_then_cut_a_file(&rig, "filed").await;
    person.move_to("filed", "ready").await;
    let sent = search_hits(&server, "filed", "Filed").await;
    assert!(
        sent.iter().any(|(_, field)| field == "title"),
        "search reaches the sent card: {sent:?}"
    );
    let (row, _) = the_one_file(&rig, &server, "filed").await;
    assert_eq!(
        search_hits(&server, "filed", CUT_FILE_WORD).await,
        [(row.to_string(), "attachment".to_owned())]
    );
}

/// On a public column the same change keeps its line's words, the file stays
/// named on the card, and search reaches it through the attachment.
#[tokio::test]
async fn private_era_control_public_cut_file_stays_named() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person.made("open", "Open", "ready", "text", &[KEPT]).await;
    person.link_then_cut_a_file(&rig, "open").await;
    let lines = lines_of(&rig, "open", links_edit).await;
    assert_eq!(lines.len(), 2, "the route under test wrote two lines");
    for line in &lines {
        let (body, _) = line_read(&server, "open", line).await;
        assert_eq!(body, EDITED_THE_LINKS);
    }
    let card = card_read(&server, "open").await;
    let [file] = card.attachments.as_slice() else {
        panic!("one file on the card: {:?}", card.attachments);
    };
    assert_eq!(file.file_name, CUT_FILE);
    assert_eq!(
        search_hits(&server, "open", CUT_FILE_WORD).await,
        [(file.attachment_id.clone(), "attachment".to_owned())]
    );
}

/// Accepted limit (p-an1 on the card, "Accept both"): an agent learns when a card
/// was born, not what it said. `created_seq` on a card born in Drafts is the write
/// of a version the history reply withholds, so the two reads differ by exactly
/// that write. On a card born public they agree, which is what makes this a limit
/// of private birth and not of the field.
#[tokio::test]
async fn history_limit_created_seq_is_a_withheld_versions_write() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    {
        let person = Person::of(&rig);
        person.born_in("born", "drafts", "text A").await;
        person.edit("born", "text B").await;
        person.move_to("born", "ready").await;
        person.born_in("open", "ready", "text A").await;
    }
    let id = rig
        .witness
        .id_for(WorkNodeKind::Card, "born")
        .expect("card id");
    let stored = rig.witness.history(&id).await.expect("stored versions");
    let first = stored.first().expect("a first version");
    assert_eq!(first.node.column.as_deref(), Some("drafts"));
    let born_at = write_number(first.window.version_start);
    assert_eq!(card_read(&server, "born").await.created_seq, born_at);
    let reply = read_history(&server, "born").await;
    assert_eq!(reply.withheld, 2);
    let shown: Vec<i64> = reply.versions.iter().map(|v| v.written_seq).collect();
    assert_eq!(shown.len(), 1, "only the version as sent reads");
    assert!(!shown.contains(&born_at), "{born_at} in {shown:?}");

    let open = read_history(&server, "open").await;
    assert_eq!(
        card_read(&server, "open").await.created_seq,
        open.versions.first().expect("a version").written_seq
    );
}

/// Accepted limit (p-an1 on the card, "Accept both"): the fixed words hide what a
/// private edit changed, not who made it or when. The line keeps the author and the
/// time it was written with, and sending never restamps either.
#[tokio::test]
async fn private_era_limit_line_keeps_its_author_and_sent_at() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    person.born_in("kept", "drafts", "text A").await;
    person.edit("kept", "text B").await;
    let edits = lines_of(&rig, "kept", |change| {
        matches!(
            change,
            BoardChange::Edited {
                title: false,
                body: true
            }
        )
    })
    .await;
    let [line] = edits.as_slice() else {
        panic!("one edit line: {edits:?}");
    };
    let written = rig.witness.node(line).await.expect("the stored line");
    let written_at = written.sent_at.clone().expect("the line has its time");
    person.move_to("kept", "ready").await;
    let sends = lines_of(&rig, "kept", |change| {
        matches!(change, BoardChange::Moved { revealed: true, .. })
    })
    .await;
    let [send] = sends.as_slice() else {
        panic!("one sending line: {sends:?}");
    };
    let sent = rig.witness.node(send).await.expect("the sending line");
    assert_ne!(
        sent.sent_at.as_deref(),
        Some(written_at.as_str()),
        "the fixture tells the edit's time from the send's"
    );
    let by_id = entry_read(&server, line).await.entry.entry;
    assert_eq!(by_id.author, "developer");
    assert_eq!(by_id.sent_at.as_deref(), Some(written_at.as_str()));
    let wanted = line.to_string();
    let card = card_read(&server, "kept").await;
    let on_card = card
        .comments
        .iter()
        .find(|entry| entry.node_id == wanted)
        .expect("the line on the card read");
    assert_eq!(on_card.author, "developer");
    assert_eq!(on_card.sent_at.as_deref(), Some(written_at.as_str()));
}

/// A declared default the `*_taken_off_*` fixtures take off a card.
const TAKEN_OFF: &str = "builder";
/// A declared default no fixture takes off.
const STILL_ON: &str = "planner";
const ASKER: &str = "orch";

async fn declare_the_defaults(rig: &Rig) {
    rig.witness_settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec![STILL_ON.to_owned(), TAKEN_OFF.to_owned()],
        })
        .await
        .expect("the defaults");
}

/// Born in Drafts going to a default, which the person swaps for a pick before
/// sending. Only a private-era line can record the taking off, so its words must
/// not be what the later routes rely on.
async fn sent_with_a_default_taken_off(rig: &Rig, key: &str, to: &str) {
    let person = Person::of(rig);
    person.made(key, key, "drafts", "text", &[TAKEN_OFF]).await;
    person.send_to(key, &[KEPT]).await;
    person.move_to(key, to).await;
}

/// The control: the same pick with no default ever taken off, so a route leaving
/// the default out for any other reason fails here.
async fn sent_with_no_default_taken_off(rig: &Rig, key: &str, to: &str) {
    let person = Person::of(rig);
    person.made(key, key, "drafts", "text", &[KEPT]).await;
    person.move_to(key, to).await;
}

/// Whom a write on `key` that picks no one goes to, by the two calls the person's
/// comment and answer routes both make in `hylla_fe_api`'s `unpicked_recipients`.
async fn unpicked_on(rig: &Rig, key: &str, asker: Option<&str>) -> Vec<String> {
    let card = Person::of(rig).card(key).await;
    let names = rig.witness_settings.board_names().await.expect("names");
    let off = rig
        .witness
        .taken_off(&card, &names)
        .await
        .expect("what the card took off");
    hylla_work::settings_request::declared_recipients(
        &rig.witness_settings,
        Person::me().as_str(),
        asker,
        &off,
    )
    .await
    .expect("the unpicked list")
}

/// Whom `key`'s latest pin line went to.
async fn pin_line_to(rig: &Rig, key: &str) -> Vec<String> {
    Person::of(rig).pin(key).await;
    let lines = lines_of(rig, key, |change| matches!(change, BoardChange::Pinned)).await;
    let [line] = lines.as_slice() else {
        panic!("one pin line: {lines:?}");
    };
    rig.witness.node(line).await.expect("the pin line").to
}

/// `Board::recipients` is private, so a later line's `to` is how it reads. A card
/// sent from a private column goes to whom it names, so this holds through the
/// sending route. The turned-public test below reaches its default-list branch.
#[tokio::test]
async fn private_era_taken_off_default_stays_off_a_sent_cards_lines() {
    let rig = Rig::new().await;
    declare_the_defaults(&rig).await;
    sent_with_a_default_taken_off(&rig, "off", "ready").await;
    sent_with_no_default_taken_off(&rig, "control", "ready").await;
    assert_eq!(pin_line_to(&rig, "off").await, [KEPT]);
    assert_eq!(pin_line_to(&rig, "control").await, [KEPT]);
}

/// A column made public sends no card, so `Board::recipients` falls back on the
/// declared defaults, and only the record of the private-era removal keeps the
/// default off.
#[tokio::test]
async fn private_era_taken_off_default_stays_off_lines_once_the_column_turns_public() {
    let rig = Rig::new().await;
    declare_the_defaults(&rig).await;
    let person = Person::of(&rig);
    person
        .made("off", "off", "secret", "text", &[TAKEN_OFF])
        .await;
    person
        .made("control", "control", "secret", "text", &[KEPT])
        .await;
    rig.make_private("secret", true).await;
    person.send_to("off", &[KEPT]).await;
    rig.make_private("secret", false).await;
    assert_eq!(pin_line_to(&rig, "off").await, [STILL_ON]);
    assert_eq!(pin_line_to(&rig, "control").await, [STILL_ON, TAKEN_OFF]);
}

#[tokio::test]
async fn private_era_taken_off_default_stays_off_an_unpicked_comment() {
    let rig = Rig::new().await;
    declare_the_defaults(&rig).await;
    sent_with_a_default_taken_off(&rig, "off", "ready").await;
    sent_with_no_default_taken_off(&rig, "control", "ready").await;
    assert_eq!(unpicked_on(&rig, "off", None).await, [STILL_ON]);
    assert_eq!(
        unpicked_on(&rig, "control", None).await,
        [STILL_ON, TAKEN_OFF]
    );
}

#[tokio::test]
async fn private_era_taken_off_default_stays_off_an_unpicked_answer() {
    let rig = Rig::new().await;
    declare_the_defaults(&rig).await;
    sent_with_a_default_taken_off(&rig, "off", "ready").await;
    sent_with_no_default_taken_off(&rig, "control", "ready").await;
    assert_eq!(
        unpicked_on(&rig, "off", Some(ASKER)).await,
        [ASKER, STILL_ON]
    );
    assert_eq!(
        unpicked_on(&rig, "control", Some(ASKER)).await,
        [ASKER, STILL_ON, TAKEN_OFF]
    );
}

/// `key`'s settings request from the asker, on the card as it stands.
async fn asked_on(rig: &Rig, key: &str) -> hylla_work::WorkNode {
    let person = Person::of(rig);
    let copy = rig.witness_settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set(&format!("probe.{key}"), &serde_json::json!(true))
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("compare");
    let card = person.card(key).await;
    rig.witness
        .ask_settings(
            &card.id,
            hylla_work::NewQuestion {
                key: format!("q-{key}"),
                author: Author::new(ASKER).expect("author"),
                title: "Approve changing Probe?".into(),
                body: "One setting.".into(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            hylla_work::AskedChange {
                reason: None,
                calls: Vec::new(),
                changes,
            },
            &person.limits,
        )
        .await
        .expect("asked")
}

/// A decision naming no one reads the removal two ways, and a fix to one alone must
/// fail here. The decision ahead, and the answer `finish_decided` writes from it,
/// read the compact removals at a pin. The answer `decide` writes for a decision
/// already recorded with no pick reads the card's thread.
#[tokio::test]
async fn private_era_taken_off_default_stays_off_an_unpicked_settings_decision() {
    let rig = Rig::new().await;
    declare_the_defaults(&rig).await;
    let waiting = hylla_work::board_columns(&rig.witness_settings)
        .await
        .expect("columns")
        .list()
        .iter()
        .find(|column| column.needs_human)
        .expect("a column asks the person")
        .name
        .clone();
    sent_with_a_default_taken_off(&rig, "offpinned", &waiting).await;
    sent_with_no_default_taken_off(&rig, "controlpinned", &waiting).await;
    sent_with_a_default_taken_off(&rig, "offthread", &waiting).await;
    sent_with_no_default_taken_off(&rig, "controlthread", &waiting).await;
    let mut recorded = Vec::new();
    for (key, wanted, through_the_thread) in [
        ("offpinned", vec![ASKER, STILL_ON], false),
        ("controlpinned", vec![ASKER, STILL_ON, TAKEN_OFF], false),
        ("offthread", vec![ASKER, STILL_ON], true),
        ("controlthread", vec![ASKER, STILL_ON, TAKEN_OFF], true),
    ] {
        let question = asked_on(&rig, key).await;
        let decided = hylla_work::settings_request::record(
            &rig.witness,
            &rig.witness_settings,
            &question.id,
            &Person::me(),
            hylla_settings::SettingsDecision::Deny { comment: None },
            None,
        )
        .await
        .expect("recorded with no pick");
        let head = rig.witness.head().await.expect("head");
        let ahead = hylla_work::settings_request::DecisionsAhead::read(
            &rig.witness,
            &head,
            &rig.witness_settings,
        )
        .await
        .expect("ahead");
        assert_eq!(
            ahead.on_question(&question.id).expect("decided").to,
            wanted,
            "{key}: the decision ahead"
        );
        if through_the_thread {
            hylla_work::settings_request::decide(
                &rig.witness,
                &rig.witness_settings,
                &question.id,
                &Person::me(),
                hylla_settings::SettingsDecision::Deny { comment: None },
                Vec::new(),
            )
            .await
            .expect("finishes the decision already recorded");
        }
        recorded.push((key, decided.answer_id, wanted));
    }
    let finished = hylla_work::settings_request::finish_decided(
        &rig.witness,
        &rig.witness_settings,
        &Person::me(),
    )
    .await
    .expect("finish");
    assert_eq!(finished.len(), 2, "the two left for the pinned read");
    for (key, answer, wanted) in recorded {
        assert_eq!(
            rig.witness.node(&answer).await.expect("the answer").to,
            wanted,
            "{key}: the answer as written"
        );
    }
}

/// The line that took a default off holds no name for an agent, in its words or in
/// its recorded change, so what keeps the default off must live somewhere an agent
/// does not read. The whole read is checked by `private_era_recipient_lines_hold_no_name`.
#[tokio::test]
async fn private_era_taken_off_default_line_holds_no_name() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    declare_the_defaults(&rig).await;
    sent_with_a_default_taken_off(&rig, "off", "ready").await;
    assert_eq!(card_read(&server, "off").await.to, [KEPT]);
    let lines = lines_of(&rig, "off", recipients_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one recipients line: {lines:?}");
    };
    let (body, change) = line_read(&server, "off", line).await;
    let change = serde_json::to_string(&change).expect("json");
    for name in [TAKEN_OFF, KEPT] {
        assert!(!body.contains(name), "{name} in the words: {body}");
        assert!(!change.contains(name), "{name} in the change: {change}");
    }
    assert_eq!(body, CHANGED_WHO);
}
