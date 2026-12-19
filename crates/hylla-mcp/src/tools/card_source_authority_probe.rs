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
//! beside a public control. `write_route_*` tests hold what a write's reply and
//! refusal say of a private row: refusal text is reply text, so it is compared
//! whole with the text for an id that never existed. A negative assertion follows
//! asserts that its fixture wrote what it denies, so it fails for the leak and
//! never for a fixture fault.
//!
//! A test named `*_limit*` pins a stated limit: what a read does, so that a
//! change to it is seen. It does not say the behaviour is wanted. Its comment
//! says why the read does this.
//!
//! Not covered: the person's own history, and the CLI and devserver history
//! routes, which carry no reader. Nor `hylla_fe_api`'s comment and answer routes:
//! that crate reaches `hylla-runtime`, which this crate must not reach even as a
//! dev-dependency, because `no_dependency_path_reaches_the_minting_crate` reads the
//! lockfile. So `*_taken_off_*` here pins only the two calls those routes make, and
//! never a route; the routes are pinned by `hylla_fe_api`'s
//! `an_unpicked_comment_leaves_out_a_default_unticked_in_a_private_column` and
//! `an_unpicked_reply_leaves_out_a_default_unticked_in_a_private_column`. The
//! reply box's tick is pinned in `recipients.test.ts`.

use std::sync::Arc;
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_settings::SettingsDb;
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::board_format::{
    BOARD_FORMATS, BoardFormat, DEFAULT_BOARD_FORMAT, prepare_board_file,
};
use hylla_work::{Author, NewCard, WorkEdgeKind, WorkGraph, WorkNodeKind};

use super::*;
use crate::ScopeBinding;
use crate::testing::{AddressedGate, Faulty};
use crate::tools::board_embed_failed::{BoardEmbedFailedParams, BoardEmbedRetryParams};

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
        Self::with_maker_as(maker, DEFAULT_BOARD_FORMAT).await
    }

    /// [`Self::new`] on a board file of `format`.
    async fn new_as(format: BoardFormat) -> Self {
        Self::with_maker_as("developer", format).await
    }

    async fn with_maker_as(maker: &str, format: BoardFormat) -> Self {
        let dir = tempfile::tempdir().expect("fixture");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let db_path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let settings_path =
            Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        prepare_board_file(db_path.as_std_path(), format).expect("board file");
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
        witness_settings
            .seed_default_board_delivery()
            .await
            .expect("declared delivery for pending and channel reads");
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
        let mut limits = Cascade::new();
        limits.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
        let mut server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_notify(hylla_config::NotifyConfig::Disabled)
            .with_settings(settings)
            .with_work_limits(hylla_work::WorkLimits::resolve(&limits).expect("limits"))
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
        ask: None,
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
                    make_project_owned: false,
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
    let rival = hylla_test_support::lock::HeldWriteLock::take(rig.db_path.as_std_path());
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
        rival.release();
        rig.writer_settled(timing.operation_ns).await;
        "dropped"
    } else {
        rival.release();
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

    /// Puts `key` at `position` in `column`.
    async fn place(&self, key: &str, column: &str, position: usize) {
        let card = self.card(key).await;
        self.board
            .place_outcome(&card, &Self::me(), column, Some(position))
            .await
            .expect("the person places");
    }

    async fn archive(&self, key: &str) {
        let card = self.card(key).await;
        self.board
            .archive(&card, &Self::me(), true)
            .await
            .expect("the person archives");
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

    async fn put_under(&self, key: &str, parent: &NodeId) {
        let card = self.card(key).await;
        self.board
            .reparent(&card, &Self::me(), Some(parent))
            .await
            .expect("the person puts the card under another");
    }

    /// A comment on `key` that records no change, whatever its words say.
    async fn comment(&self, key: &str, line: &str, body: &str, to: &[&str]) -> NodeId {
        let card = self.card(key).await;
        self.work
            .create(
                hylla_work::NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: line.into(),
                    author: Self::me(),
                    body: body.into(),
                    to: to.iter().map(|name| (*name).to_owned()).collect(),
                },
                &[(WorkEdgeKind::On, card.id)],
            )
            .await
            .expect("comment")
            .id
    }

    /// Keep the words stable when retargeting. A real add or cut edits the words too.
    async fn set_links(&self, key: &str, links: hylla_work::ItemLinks) {
        let card = self.card(key).await;
        self.board
            .edit_with_links(
                &card,
                &Self::me(),
                None,
                Some(link_words(&links.links)),
                Some(links),
                &self.limits,
            )
            .await
            .expect("the person changes the links");
    }

    /// Give a links-only edit keys it can retarget without changing the text.
    async fn placeholders(&self, rig: &Rig, key: &str, keys: &[&str]) -> Vec<hylla_work::NewLink> {
        let note = self.comment(KEY, "placeholder", "Earlier note", &[]).await;
        let links: Vec<_> = keys
            .iter()
            .map(|k| hylla_work::NewLink {
                key: (*k).into(),
                target: hylla_work::NewLinkTarget::Comment(note.clone()),
            })
            .collect();
        self.link_all(rig, key, links.clone()).await;
        links
    }

    /// An edit naming exactly `links`.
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
        self.named_file_link(rig, CUT_FILE, CUT_FILE_BYTES).await
    }

    /// As [`Self::file_link`], for a file of this name and these bytes.
    async fn named_file_link(
        &self,
        rig: &Rig,
        name: &str,
        bytes: &[u8],
    ) -> (tempfile::TempDir, String, hylla_work::NewLink) {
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
        let file = folder.join(name);
        std::fs::write(&file, bytes).expect("file");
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

    /// An edit naming the links that go by key: the one way a link to a card whose
    /// work is still open goes, since an edit resending the links refuses to drop it.
    async fn remove_links(&self, key: &str, keys: &[&str], replacements: Vec<hylla_work::NewLink>) {
        let card = self.card(key).await;
        self.board
            .patch(
                &card,
                &Self::me(),
                hylla_work::CardPatch {
                    links_add: hylla_work::ItemLinks {
                        links: replacements,
                        ..hylla_work::ItemLinks::none()
                    },
                    links_remove: keys.iter().map(|k| (*k).to_owned()).collect(),
                    ..Default::default()
                },
                &self.limits,
            )
            .await
            .expect("the person removes the links");
    }

    async fn link_then_cut_a_file(&self, rig: &Rig, key: &str) {
        let _project = self.link_a_file(rig, key).await;
        self.cut_the_links(key).await;
    }
}

fn link_words(links: &[hylla_work::NewLink]) -> String {
    let mut keys: Vec<_> = links.iter().map(|l| &l.key).collect();
    keys.sort();
    let mut text = "text".to_owned();
    for key in keys {
        text.push_str(&format!(" [link](./ref/{key})"));
    }
    text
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
/// reads. A was never sent: reading it is the leak.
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
                write_number(v.window.snapshot_start),
                v.window.snapshot_end.map(write_number),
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
    // The line taking the card into Drafts keeps its two ends, as agents were told
    // of that move when it happened; no version names the column.
    let versions = serde_json::to_string(&reply.versions).expect("json");
    assert!(!versions.contains("drafts"), "{versions}");
    for line in &reply.board_changes {
        let by_id = entry_read(
            &server,
            &crate::tools::search::parse_node_id(line.node_id.clone()),
        )
        .await
        .entry
        .entry;
        assert_eq!((&line.body, &line.change), (&by_id.body, &by_id.change));
    }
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

/// Limit: privacy is the flag read now, so making a column public shows the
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

/// Limit: the flag read now also reaches back, so a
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

/// Limit: removing a private column leaves no flag to read, so its old versions pass
/// and the reply says none was withheld, with no re-add needed.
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
            include_threads: Some(true),
            ..Default::default()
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
// The writer's own words; `private_era_edit_words_are_the_mark_and_stay_as_stored`
// pins them as literals, once.
const EDITED_THE_TITLE: &str = hylla_work::PRIVATE_TITLE_WORDS;
const EDITED_TITLE_AND_TEXT: &str = hylla_work::PRIVATE_TITLE_AND_TEXT_WORDS;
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
            include_threads: Some(true),
            ..Default::default()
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

/// The card's history as `server` reads it; `None` for a card-pinned agent,
/// which has no history route.
async fn history_of(server: &HyllaServer, key: &str) -> Option<CardHistoryOutput> {
    match server
        .run_card_history(CardHistoryParams {
            card_key: key.into(),
        })
        .await
    {
        Ok(history) => Some(history),
        Err(CardToolError::OrchOnly { .. }) => None,
        Err(other) => panic!("history of {key}: {other:?}"),
    }
}

/// One board-change line's words and recorded change, as `hylla_card_history`
/// and `hylla_board_entry_get` both return them. The card's thread never
/// carries it.
async fn line_read(
    server: &HyllaServer,
    key: &str,
    line: &NodeId,
) -> (String, Option<serde_json::Value>) {
    let wanted = line.to_string();
    let card = card_read(server, key).await;
    assert!(
        !card.comments.iter().any(|entry| entry.node_id == wanted),
        "{wanted} is in the card's thread"
    );
    let by_id = entry_read(server, line).await.entry.entry;
    if let Some(history) = history_of(server, key).await {
        let in_history = history
            .board_changes
            .iter()
            .find(|entry| entry.node_id == wanted)
            .unwrap_or_else(|| panic!("{wanted} is not in the card's history"));
        assert_eq!(
            (&in_history.body, &in_history.change),
            (&by_id.body, &by_id.change),
            "the two routes read one line"
        );
    }
    (by_id.body, by_id.change)
}

/// All an agent reads of the card, its history and `lines`, whatever field it
/// lands in.
async fn agent_reads(server: &HyllaServer, key: &str, lines: &[NodeId]) -> String {
    let mut all = serde_json::to_string(&card_read(server, key).await).expect("json");
    if let Some(history) = history_of(server, key).await {
        all.push_str(&serde_json::to_string(&history).expect("json"));
    }
    for line in lines {
        all.push_str(&serde_json::to_string(&entry_read(server, line).await).expect("json"));
    }
    all
}

/// Every reason, so a probe sees each node the search reached, not only the best few.
async fn search(server: &HyllaServer, word: &str) -> crate::tools::board_search::BoardSearchOutput {
    server
        .run_board_search(crate::tools::board_search::BoardSearchParams {
            query: Some(word.into()),
            all_reasons: Some(true),
            ..Default::default()
        })
        .await
        .expect("an agent searches")
}

/// What the search report says of `word` with `withheld` columns unread. The person's
/// read leaves out no column, and an agent's reply does not carry the metadata count.
async fn report_of(rig: &Rig, word: &str, withheld: &[&str]) -> hylla_work::BoardSearchReport {
    rig.witness
        .search_board(
            &hylla_work::BoardSearch {
                query: Some(hylla_work::BoardQuery::Keyword(word.into())),
                withheld: withheld.iter().map(|column| (*column).to_owned()).collect(),
                ..Default::default()
            },
            None,
        )
        .await
        .expect("the report")
        .report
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

/// The person's own keyword search for `word`: it withholds no column, and
/// like an agent's it reads no board-change line, since a line is the card's
/// history and not its thread.
async fn person_search(rig: &Rig, word: &str) -> hylla_work::BoardSearchPage {
    rig.witness
        .search_board(
            &hylla_work::BoardSearch {
                query: Some(hylla_work::BoardQuery::Keyword(word.into())),
                ..Default::default()
            },
            None,
        )
        .await
        .expect("the person's search")
}

/// The nodes on `key` the person's own search for `word` matched, with the field
/// each matched in.
async fn person_hits(rig: &Rig, key: &str, word: &str) -> Vec<(String, String)> {
    person_search(rig, word)
        .await
        .cards
        .into_iter()
        .filter(|card| card.key == key)
        .flat_map(|card| card.reasons)
        .map(|reason| {
            let field = serde_json::to_value(reason.field).expect("json");
            (
                reason.node.to_string(),
                field.as_str().expect("a field name").to_owned(),
            )
        })
        .collect()
}

/// The score the person's own search for `word` gives `node`, which it must reach.
async fn person_score(rig: &Rig, word: &str, node: &NodeId) -> f64 {
    person_search(rig, word)
        .await
        .cards
        .iter()
        .flat_map(|card| &card.reasons)
        .find(|reason| &reason.node == node)
        .unwrap_or_else(|| panic!("the person's search did not reach {node}"))
        .score
}

/// Whether the person's own search for `word` names `node` as a reason.
async fn person_reaches(rig: &Rig, word: &str, node: &NodeId) -> bool {
    person_search(rig, word)
        .await
        .cards
        .iter()
        .flat_map(|card| &card.reasons)
        .any(|reason| &reason.node == node)
}

/// The words `line` is stored with, lower-cased: what a search would match
/// were a board-change line searchable.
async fn stored_words(rig: &Rig, line: &NodeId) -> String {
    rig.witness
        .node(line)
        .await
        .expect("the line")
        .body
        .to_lowercase()
}

/// Whether `reply` names `node` as a reason anywhere.
fn reaches(reply: &crate::tools::board_search::BoardSearchOutput, node: &NodeId) -> bool {
    reply
        .cards
        .iter()
        .flat_map(|card| &card.reasons)
        .any(|reason| reason.node_id == node.as_str())
}

/// The score `reply` gives `node`, which it must have reached.
fn score_of(reply: &crate::tools::board_search::BoardSearchOutput, node: &NodeId) -> f64 {
    reply
        .cards
        .iter()
        .flat_map(|card| &card.reasons)
        .find(|reason| reason.node_id == node.as_str())
        .unwrap_or_else(|| panic!("search did not reach {node}: {reply:?}"))
        .score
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
/// replaces and for a title it set and a later write replaced.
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

/// The control: a public rename line names the old title, yet no search finds
/// it there, the person's or an agent's, since a line is the card's history. A
/// real comment naming the old title is found by both, on the comment alone, so
/// the word is searchable and only the line is left out.
#[tokio::test]
async fn private_era_control_public_rename_line_names_the_replaced_title_and_no_search_finds_it() {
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
    assert!(
        stored_words(&rig, line)
            .await
            .contains(&OLD_TITLE.to_lowercase()),
        "the fixture: the line says the old title"
    );
    let plain = person
        .comment(
            "open",
            "oldtitlenote",
            &format!("{OLD_TITLE} note"),
            &[KEPT],
        )
        .await;
    let only_the_comment = [(plain.to_string(), "comment".to_owned())];
    assert_eq!(person_hits(&rig, "open", OLD_TITLE).await, only_the_comment);
    assert_eq!(
        search_hits(&server, "open", OLD_TITLE).await,
        only_the_comment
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
    let mut read = Vec::new();
    for line in &lines {
        let (body, change) = line_read(&server, "flip", line).await;
        read.push((body, change.expect("a change").to_string()));
    }
    read.sort();
    let public = serde_json::json!({"action": "recipients", "removed": [BRIEFLY_ADDED]});
    let marked = serde_json::json!({"action": "recipients"});
    assert_eq!(
        read,
        [
            (CHANGED_WHO.to_owned(), marked.to_string()),
            (format!("Removed {BRIEFLY_ADDED}."), public.to_string()),
        ]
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
    let [line] = lines.as_slice() else {
        panic!("the route under test wrote one line: {lines:?}");
    };
    // The index holds this row's stored change, name included, so an empty result
    // below says the match check reads only the words.
    assert!(
        matches!(
            rig.witness.node(line).await.expect("the line").change,
            Some(BoardChange::Recipients { removed, .. }) if removed == [DROPPED]
        ),
        "the line must hold the name search is asked for"
    );
    let sent = search_hits(&server, "picked", "Picked").await;
    assert!(
        sent.iter().any(|(_, field)| field == "title"),
        "search reaches the sent card: {sent:?}"
    );
    let dropped = search_hits(&server, "picked", DROPPED).await;
    assert!(dropped.is_empty(), "{dropped:?}");
}

/// A word no row on the board holds, so a reply to it is what a search looks like
/// when nothing hides the word asked for.
const NEVER_USED: &str = "neverusedwalrus";
const PRIVATE_BODY_WORD: &str = "privatebodymarmot";
/// The key of a private parent, and so one word of its id: the index's default
/// tokenizer splits the stored id at its `.`, `@` and `/`. Letters only, as a `-`
/// would split it too.
const HIDDEN_PARENT_WORD: &str = "hiddenparentlynx";

/// A count, score or filter built from text the reader cannot see is that text, so a
/// search for a hidden word with no visible hit must return what a search for a word
/// that exists nowhere returns, in every field. A hidden word that also has a visible
/// hit is not covered: counts and hits stay clean, and the score does not, as the
/// limit below pins. Both searches read one board at one write, so nothing else can
/// differ. Keyword mode only: vector and mixed need embeddings, and neither embeds a
/// line's change. The hidden words sit in a marked line's names, a closed title, a
/// private card's text, and a stored re-parent line's private parent id.
#[tokio::test]
async fn private_era_search_for_hidden_text_replies_as_for_a_word_never_used() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("picked", OLD_TITLE, "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.rename("picked", SENT_TITLE).await;
    person.send_to("picked", &[KEPT, BRIEFLY_ADDED]).await;
    person.send_to("picked", &[KEPT]).await;
    person
        .made(HIDDEN_PARENT_WORD, "Parent", "drafts", "text", &[KEPT])
        .await;
    let parent = person.card(HIDDEN_PARENT_WORD).await.id;
    person.put_under("picked", &parent).await;
    person.move_to("picked", "ready").await;
    person
        .made("hidden", "Hidden", "drafts", PRIVATE_BODY_WORD, &[KEPT])
        .await;

    // The stored line holds the parent's id, and the agent's read of it does not.
    let reparented = lines_of(&rig, "picked", |change| {
        matches!(change, BoardChange::Reparented { .. })
    })
    .await;
    let [reparented] = reparented.as_slice() else {
        panic!("one re-parent line: {reparented:?}");
    };
    assert_eq!(
        rig.witness.node(reparented).await.expect("the line").change,
        Some(BoardChange::Reparented {
            from: None,
            to: Some(parent.clone()),
        })
    );
    assert!(
        parent.as_str().ends_with(&format!("/{HIDDEN_PARENT_WORD}")),
        "{parent}"
    );
    let read = serde_json::to_string(&entry_read(&server, reparented).await).expect("json");
    assert!(!read.contains(HIDDEN_PARENT_WORD), "{read}");

    let lines = lines_of(&rig, "picked", recipients_edit).await;
    assert_eq!(lines.len(), 2, "the route under test wrote two lines");
    let mut stored = String::new();
    for line in &lines {
        let node = rig.witness.node(line).await.expect("the stored line");
        assert_eq!(node.body, CHANGED_WHO);
        stored.push_str(&format!("{:?}", node.change));
    }
    for name in MARKED_NAMES {
        assert!(stored.contains(name), "the fixture stores {name}: {stored}");
    }
    let hidden = person.card("hidden").await;
    assert_eq!(
        hidden.body, PRIVATE_BODY_WORD,
        "the fixture stores the word"
    );

    // The word truly reaches the line's index row, so an equal reply below is not a
    // word the index never held. Drafts is withheld as for an agent, which leaves the
    // parent's own row out, and this line is what remains.
    assert_eq!(
        report_of(&rig, HIDDEN_PARENT_WORD, &["drafts"])
            .await
            .metadata_only_hits,
        1,
        "the index holds the parent's id on the stored line"
    );

    let reply = async |query: &str, every_word: bool| {
        let output = server
            .run_board_search(crate::tools::board_search::BoardSearchParams {
                query: Some(query.into()),
                every_word: Some(every_word),
                all_reasons: Some(true),
                ..Default::default()
            })
            .await
            .expect("an agent searches");
        serde_json::to_value(&output).expect("json")
    };
    let never = reply(NEVER_USED, false).await;
    assert_eq!(
        never["matched"],
        serde_json::json!({"exactly": 0}),
        "{never}"
    );
    assert!(
        never["filtered"].get("metadata_only_hits").is_none(),
        "{never}"
    );
    for word in [
        DROPPED,
        BRIEFLY_ADDED,
        OLD_TITLE,
        PRIVATE_BODY_WORD,
        HIDDEN_PARENT_WORD,
    ] {
        assert_eq!(reply(word, false).await, never, "{word}");
    }

    // Beside a word the line does say, a hidden word must not raise its score, and
    // must not meet an every-word filter.
    let beside = |word: &str| format!("{word} changed");
    let shown = reply(&beside(NEVER_USED), false).await;
    let found = shown["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .filter(|card| card["card_id"] == "picked")
        .flat_map(|card| card["reasons"].as_array().expect("reasons"))
        .filter(|reason| lines.iter().any(|line| reason["node_id"] == line.as_str()))
        .count();
    assert_eq!(
        found, 0,
        "an agent's search reaches no board-change line, by its words or its names: {shown}"
    );
    for word in MARKED_NAMES {
        assert_eq!(reply(&beside(word), false).await, shown, "{word}");
        assert_eq!(
            reply(&beside(word), true).await,
            reply(&beside(NEVER_USED), true).await,
            "{word}, every word"
        );
    }
}

/// The person may see a marked line's names, so the report the person reads counts the
/// line's row like any other metadata hit, and an agent's reply has no such count.
#[tokio::test]
async fn private_era_search_person_report_counts_a_marked_line_and_an_agents_reply_has_no_count() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("marked", "Marked", "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("marked", &[KEPT]).await;
    person.move_to("marked", "ready").await;
    let lines = lines_of(&rig, "marked", recipients_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one recipients line: {lines:?}");
    };
    assert_eq!(
        rig.witness.node(line).await.expect("the line").body,
        CHANGED_WHO
    );

    assert_eq!(report_of(&rig, DROPPED, &[]).await.metadata_only_hits, 1);
    let reply = serde_json::to_value(search(&server, DROPPED).await).expect("json");
    assert_eq!(
        reply["matched"],
        serde_json::json!({"exactly": 0}),
        "{reply}"
    );
    assert!(
        reply["filtered"].get("metadata_only_hits").is_none(),
        "{reply}"
    );
}

/// Only a recipients line is a mark. A plain comment in the same words hides no name,
/// so it keeps a real score and its index row counts on the person's report. The marked
/// line beside it is the card's history, so no search reaches it at all.
#[tokio::test]
async fn private_era_search_control_plain_comment_in_the_fixed_words_keeps_score_and_count() {
    const ADDRESSEE: &str = "plainaddresseeheron";
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("plain", "Plain", "ready", "text", &[KEPT])
        .await;
    let plain = person
        .comment("plain", "same-words", CHANGED_WHO, &[ADDRESSEE])
        .await;
    assert_eq!(
        rig.witness.node(&plain).await.expect("the comment").change,
        None,
        "the fixture is a plain comment"
    );
    person
        .made("marked", "Marked", "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("marked", &[KEPT]).await;
    person.move_to("marked", "ready").await;
    let lines = lines_of(&rig, "marked", recipients_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one recipients line: {lines:?}");
    };
    assert_eq!(
        rig.witness.node(line).await.expect("the line").body,
        CHANGED_WHO
    );

    let reply = search(&server, "changed").await;
    assert!(score_of(&reply, &plain) > 0.0, "{reply:?}");
    assert!(
        !reaches(&reply, line),
        "an agent's search reads no board-change line: {reply:?}"
    );
    assert!(person_score(&rig, "changed", &plain).await > 0.0);
    assert!(
        !person_reaches(&rig, "changed", line).await,
        "the person's search reads no board-change line"
    );

    // The name is in the comment's stored `to` and not in its words.
    let counted = search(&server, ADDRESSEE).await;
    assert_eq!(
        counted.matched,
        crate::tools::board_search::MatchCountDto::Exactly(0),
        "{counted:?}"
    );
    assert_eq!(report_of(&rig, ADDRESSEE, &[]).await.metadata_only_hits, 1);
}

/// Limit: bm25 reads the whole index, so hidden rows holding a word move the score of
/// a visible row holding that word. Counts and hits stay clean, and this score does
/// not. Card reply-fields-built-from-hidden-rows-2026-11-01 holds that question. The
/// two comments are the same length and score alike until the card naming `DROPPED`
/// exists. Its marked line and its closed version then both hold the word, so the
/// hidden rows move the score, and this test does not tell which of them.
#[tokio::test]
async fn private_era_search_limit_score_on_a_visible_hit_moves_with_a_hidden_row() {
    /// As long as `DROPPED`, and on no hidden row.
    const VISIBLE_ONLY: &str = "visibleheron";
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person.made("open", "Open", "ready", "text", &[KEPT]).await;
    let shared = person
        .comment("open", "first", &format!("{DROPPED} note"), &[KEPT])
        .await;
    let alone = person
        .comment("open", "other", &format!("{VISIBLE_ONLY} note"), &[KEPT])
        .await;
    assert_eq!(
        score_of(&search(&server, DROPPED).await, &shared),
        score_of(&search(&server, VISIBLE_ONLY).await, &alone),
        "no hidden row yet, so the two rows must score alike"
    );

    person
        .made("picked", "Picked", "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("picked", &[KEPT]).await;
    person.move_to("picked", "ready").await;
    let lines = lines_of(&rig, "picked", recipients_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one recipients line: {lines:?}");
    };
    let stored = rig.witness.node(line).await.expect("the line");
    assert_eq!(stored.body, CHANGED_WHO);
    assert!(
        matches!(&stored.change, Some(BoardChange::Recipients { removed, .. }) if removed == &[DROPPED]),
        "the marked line holds the word: {:?}",
        stored.change
    );

    assert_ne!(
        score_of(&search(&server, DROPPED).await, &shared),
        score_of(&search(&server, VISIBLE_ONLY).await, &alone),
        "the hidden rows move the visible row's score"
    );
}

/// The control: a public recipients line says the name it dropped, yet no search
/// reaches it, the person's or an agent's, since a line is the card's history. A
/// real comment naming the same name is found by both with a real score, on the
/// comment alone, so the name is searchable and only the line is left out.
#[tokio::test]
async fn private_era_control_public_recipient_line_names_the_dropped_name_and_no_search_finds_it() {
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
    assert!(
        stored_words(&rig, line).await.contains(DROPPED),
        "the fixture: the line says the dropped name"
    );
    let plain = person
        .comment("open", "droppednote", &format!("{DROPPED} note"), &[KEPT])
        .await;
    let only_the_comment = [(plain.to_string(), "comment".to_owned())];
    assert_eq!(person_hits(&rig, "open", DROPPED).await, only_the_comment);
    assert_eq!(
        search_hits(&server, "open", DROPPED).await,
        only_the_comment
    );
    assert!(person_score(&rig, DROPPED, &plain).await > 0.0);
    let reply = search(&server, DROPPED).await;
    assert!(score_of(&reply, &plain) > 0.0, "{reply:?}");
    assert!(!person_reaches(&rig, DROPPED, line).await);
    assert!(!reaches(&reply, line), "{reply:?}");
}

/// The lines a file's link and its cut write.
#[tokio::test]
async fn private_era_file_lines_say_only_that_files_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("filed", "Filed", "drafts", "text", &[KEPT])
        .await;
    let original = person.placeholders(&rig, "filed", &["f"]).await;
    let _project = person.link_a_file(&rig, "filed").await;
    person.link_all(&rig, "filed", original).await;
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
    person.placeholders(&rig, "linking", &["c"]).await;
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
    let original = person.placeholders(&rig, "linking", &["c"]).await;
    person.link_a_card(&rig, "linking", &target).await;
    let linked = lines_of(&rig, "linking", links_edit).await;
    // `linked-to` is still open, so its link goes only by name.
    person.remove_links("linking", &["c"], original).await;
    let cut = new_links_line(&rig, "linking", &linked).await;
    person.cut_the_links("linking").await;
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
    let mut initial = person.placeholders(&rig, "kept", &["c"]).await;
    initial.push(file.clone());
    person.link_all(&rig, "kept", initial).await;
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
    let note = person.comment(KEY, "substitute", "Earlier note", &[]).await;
    let substitute = hylla_work::NewLink {
        key: "f".into(),
        target: hylla_work::NewLinkTarget::Comment(note.clone()),
    };
    person
        .link_all(&rig, "cut", vec![card_link(&target), substitute])
        .await;
    let line = new_links_line(&rig, "cut", &before).await;
    person.move_to("cut", "ready").await;
    assert_eq!(line_read(&server, "cut", &line).await.0, CHANGED_FILES);
    assert_eq!(
        links_by_key(&server, "cut").await,
        [
            card_link_dto("linked-to", &target),
            LinkDto {
                key: "f".into(),
                target: LinkTargetDto::Comment {
                    node_id: note.to_string(),
                    card_id: Some(KEY.into())
                }
            }
        ],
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
    person.placeholders(&rig, "both", &["c", "f"]).await;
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

/// One file swapped for another in one write leaves as many file links as it found,
/// so a fix that counts them says the wrong words here.
#[tokio::test]
async fn private_era_swapping_one_file_for_another_says_files_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person.made("swap", "Swap", "drafts", "text", &[KEPT]).await;
    let (_first_project, _first, first) = person.file_link(&rig).await;
    let (_second_project, _second, second) = person
        .named_file_link(&rig, "swappedinquokka.md", b"another file\n")
        .await;
    person.link_all(&rig, "swap", vec![first]).await;
    let before = lines_of(&rig, "swap", links_edit).await;
    let id = person.card("swap").await.id;
    let old = rig.witness.attachments_of(&id).await.expect("files");
    let [old] = old.as_slice() else {
        panic!("one file before the swap: {old:?}");
    };
    person.link_all(&rig, "swap", vec![second]).await;
    let line = new_links_line(&rig, "swap", &before).await;
    person.move_to("swap", "ready").await;
    assert_eq!(line_read(&server, "swap", &line).await.0, CHANGED_FILES);
    let files = rig.witness.attachments_of(&id).await.expect("files");
    let new = files
        .iter()
        .find(|file| file.id != old.id)
        .expect("the swap attached the new file");
    assert_eq!(
        links_by_key(&server, "swap").await,
        [file_link_dto(&new.id)],
        "one file link before, one after, and it is another file"
    );
}

/// Linking again a file the card still holds attaches nothing, so a fix asking only
/// whether the write attached a file says the wrong words here.
#[tokio::test]
async fn private_era_linking_a_cut_file_again_says_files_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("again", "Again", "drafts", "text", &[KEPT])
        .await;
    let (_project, _path, file) = person.file_link(&rig).await;
    person.link_all(&rig, "again", vec![file.clone()]).await;
    person.placeholders(&rig, "again", &["f"]).await;
    let id = person.card("again").await.id;
    let before = lines_of(&rig, "again", links_edit).await;
    person.link_all(&rig, "again", vec![file]).await;
    assert_eq!(
        rig.witness.attachments_of(&id).await.expect("files").len(),
        1,
        "the write reused the attachment"
    );
    let line = new_links_line(&rig, "again", &before).await;
    person.move_to("again", "ready").await;
    assert_eq!(line_read(&server, "again", &line).await.0, CHANGED_FILES);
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
    person.placeholders(&rig, "filed", &["f"]).await;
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
    let original = person.placeholders(&rig, "flip", &["f"]).await;
    let _project = person.link_a_file(&rig, "flip").await;
    rig.make_private("secret", false).await;
    person.link_all(&rig, "flip", original).await;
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

/// A file cut in Drafts reaches an agent on the sent card's read with every field
/// below, and only the link goes: the fixed line words do not reach the attachment
/// row, and cutting a link leaves that row. This pins a real leak and is not its fix,
/// which card attachment-cut-in-drafts-reaches-agents-2026-10-31 holds. It fails loud
/// when that fix lands.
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

/// A file cut in Drafts is found by its name, on the attachment's own node, while the
/// sent card stays searchable by title. This pins the same real leak on search and is
/// not its fix, which card attachment-cut-in-drafts-reaches-agents-2026-10-31 holds. It
/// fails loud when that fix lands.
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
    let original = person.placeholders(&rig, "open", &["f"]).await;
    let _project = person.link_a_file(&rig, "open").await;
    person.link_all(&rig, "open", original).await;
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

/// Limit: an agent learns when a card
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
    let born_at = write_number(first.window.snapshot_start);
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

/// Limit: the fixed words hide what a
/// private edit changed, not who made it or when. The line keeps the author and the
/// time it was written with, and sending never restamps either.
#[tokio::test]
async fn private_era_limit_line_keeps_its_author_and_sent_at() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("kept", OLD_TITLE, "drafts", "text A", &[KEPT])
        .await;
    person.rename("kept", SENT_TITLE).await;
    let edits = lines_of(&rig, "kept", title_edit).await;
    let [line] = edits.as_slice() else {
        panic!("one rename line: {edits:?}");
    };
    let written = rig.witness.node(line).await.expect("the stored line");
    assert_eq!(written.body, EDITED_THE_TITLE, "a fixed-words line");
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
    let history = read_history(&server, "kept").await;
    let in_history = history
        .board_changes
        .iter()
        .find(|entry| entry.node_id == wanted)
        .expect("the line in the card's history");
    assert_eq!(in_history.author, "developer");
    assert_eq!(in_history.sent_at.as_deref(), Some(written_at.as_str()));
}

/// As the limit above, for a recipients line as well as a rename: a fix that
/// restamped only one kind of fixed-words line would pass above and fail here.
#[tokio::test]
async fn private_era_limit_fixed_words_lines_keep_their_author_and_sent_at() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("stamped", OLD_TITLE, "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.rename("stamped", SENT_TITLE).await;
    person.send_to("stamped", &[KEPT]).await;
    let mut lines = lines_of(&rig, "stamped", title_edit).await;
    lines.extend(lines_of(&rig, "stamped", recipients_edit).await);
    assert_eq!(lines.len(), 2, "one line of each");
    let mut written = Vec::new();
    for line in &lines {
        let stored = rig.witness.node(line).await.expect("the stored line");
        written.push(stored.sent_at.expect("the line has its time"));
    }
    person.move_to("stamped", "ready").await;
    for (line, at) in lines.iter().zip(&written) {
        let by_id = entry_read(&server, line).await.entry.entry;
        assert_eq!(by_id.author, "developer");
        assert_eq!(by_id.sent_at.as_deref(), Some(at.as_str()));
    }
}

/// A line already stored keeps these words, and they are its only mark. Rewording a
/// constant would show the columns and places of every line stored in the old words.
#[test]
fn private_era_move_and_settle_words_stay_as_stored() {
    assert_eq!(
        hylla_work::PRIVATE_MOVE_WORDS,
        "Moved while private.",
        "the move words are stored"
    );
    assert_eq!(
        hylla_work::PRIVATE_SETTLE_WORDS,
        "Decided while private.",
        "the settle words are stored"
    );
}

/// The words of a private-era edit are the mark an answered question's words
/// check reads, and a line already stored keeps them. Rewording one would
/// leave every line stored in the old words unreadable as a private edit, so
/// the three are pinned here as literals, on the writer and on the reader.
#[test]
fn private_era_edit_words_are_the_mark_and_stay_as_stored() {
    assert_eq!(
        hylla_work::PRIVATE_TITLE_WORDS,
        "Edited the title.",
        "the title words are stored"
    );
    assert_eq!(
        hylla_work::PRIVATE_TITLE_AND_TEXT_WORDS,
        "Edited the title and the text.",
        "the title and text words are stored"
    );
    assert_eq!(
        hylla_work::PRIVATE_TEXT_WORDS,
        "Edited the text while private.",
        "the text words are stored, and never the public words a text-only edit in a \
         public column carries"
    );
}

/// The fixed words are the mark `change_wire` reads, and a line already stored keeps
/// them. Rewording the writer alone would store lines the reader never strips, and
/// rewording both would strip no line stored before, so the words are pinned here as
/// a literal, on the writer's stored line and on the reader's stripping.
#[tokio::test]
async fn private_era_recipient_words_are_the_mark_for_writer_and_reader() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    assert_eq!(
        hylla_work::PRIVATE_RECIPIENTS_WORDS,
        "Changed who it goes to."
    );
    let person = Person::of(&rig);
    person
        .made("worded", "Worded", "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("worded", &[KEPT]).await;
    let lines = lines_of(&rig, "worded", recipients_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one recipients line: {lines:?}");
    };
    let stored = rig.witness.node(line).await.expect("the stored line");
    assert_eq!(
        stored.body,
        hylla_work::PRIVATE_RECIPIENTS_WORDS,
        "the writer"
    );
    assert!(
        matches!(&stored.change, Some(BoardChange::Recipients { removed, .. }) if removed == &[DROPPED]),
        "the names stay stored: {:?}",
        stored.change
    );
    person.move_to("worded", "ready").await;
    assert_eq!(
        line_read(&server, "worded", line).await.1,
        Some(serde_json::json!({"action": "recipients"})),
        "the reader"
    );
}

/// Limit: a comment written in Drafts with an explicit pick keeps that pick, and its
/// readers see it after sending, as the comment itself was on screen when the card
/// was sent. A dropped recipient named only on the comment is therefore read through
/// its `to`. This holds the agent's read; `hylla_fe_api`'s
/// `a_comment_with_a_pick_in_a_private_column_keeps_it_after_sending_limit` holds the
/// write.
#[tokio::test]
async fn private_era_comment_with_a_pick_keeps_it_after_sending_limit() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("noted", "Noted", "drafts", "text", &[KEPT])
        .await;
    let card = person.card("noted").await;
    let comment = person
        .work
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "picked-in-drafts".into(),
                author: Person::me(),
                body: "comment with a pick".into(),
                to: vec![DROPPED.to_owned()],
            },
            &[(WorkEdgeKind::On, card.id)],
        )
        .await
        .expect("comment");
    person.move_to("noted", "ready").await;
    let read = card_read(&server, "noted").await;
    let wanted = comment.id.to_string();
    let on_card = read
        .comments
        .iter()
        .find(|entry| entry.node_id == wanted)
        .expect("the comment on the card read");
    assert_eq!(on_card.to, [DROPPED]);
    assert_eq!(
        entry_read(&server, &comment.id).await.entry.entry.to,
        [DROPPED]
    );
}

/// Public answer-time words survive later edits; private answer-time words do not.
#[tokio::test]
async fn answered_question_words_follow_the_text_write_through_real_private_moves() {
    for private_answer in [false, true] {
        let mut rig = Rig::new().await;
        rig.witness_settings
            .seed_default_board_delivery()
            .await
            .expect("declared delivery for pending");
        let server = rig.server(None).await;
        assert_drafts_private(&rig).await;
        let person = Person::of(&rig);
        person
            .made(
                "answer-source",
                "Public title",
                "ready",
                "Public words",
                &[AGENT],
            )
            .await;
        let card = person.card("answer-source").await;
        let question = person
            .work
            .ask_about_card(&card, Person::me(), &person.limits, None)
            .await
            .expect("automatic question while public");
        person.move_to("answer-source", "drafts").await;
        let draft = person.card("answer-source").await;
        assert_eq!(draft.column.as_deref(), Some("drafts"));
        assert_ne!(draft.uuid, card.uuid, "moving into Drafts writes a version");
        if !private_answer {
            person.move_to("answer-source", "ready").await;
        }
        person.edit("answer-source", "Answer-time words").await;
        let edited = person.card("answer-source").await;
        let pinned = person
            .board
            .pin(&edited, &Person::me(), true)
            .await
            .expect("pin after text edit");
        assert_ne!(pinned.uuid, edited.uuid, "metadata writes a later version");
        assert_eq!(pinned.body, edited.body);
        if private_answer {
            // A public historical column leaves the text-write mark as the only barrier.
            person.move_to("answer-source", "ready").await;
        }
        let answer = person
            .work
            .answer_addressed(&question, Person::me(), "yes", vec![AGENT.to_owned()])
            .await
            .expect("answer");
        let answer_version = person
            .work
            .node_version(&answer.id)
            .await
            .expect("stored answer");
        let before = Snapshot::new(answer_version.window.snapshot_start.value() - 1);
        let history = person
            .work
            .history(&card.id)
            .await
            .expect("stored card versions");
        let edited_version = history
            .iter()
            .find(|version| version.node.uuid == edited.uuid)
            .expect("stored text edit");
        let answer_time = history
            .iter()
            .find(|version| {
                version.window.snapshot_start <= before
                    && version.window.snapshot_end.is_none_or(|end| before < end)
            })
            .expect("card version at answer minus one");
        assert!(
            answer_time.window.snapshot_start > edited_version.window.snapshot_start,
            "the answer must read a later producer than the text edit"
        );
        assert_eq!(
            edited_version.node.column.as_deref(),
            Some(if private_answer { "drafts" } else { "ready" })
        );
        assert_eq!(answer_time.node.title, edited_version.node.title);
        assert_eq!(answer_time.node.body, edited_version.node.body);
        let historical = person
            .work
            .card_at(&card.id, before)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(historical.node.uuid, answer_time.node.uuid);
        assert_eq!(historical.column.as_deref(), Some("ready"));
        if private_answer {
            person.move_to("answer-source", "drafts").await;
        }
        person
            .rename_with_text("answer-source", "Sent title", "Sent words")
            .await;
        if private_answer {
            person.move_to("answer-source", "ready").await;
        }
        let sent = person.card("answer-source").await;
        assert_eq!(sent.column.as_deref(), Some("ready"));
        assert!(
            hylla_work::board_columns(&rig.witness_settings)
                .await
                .expect("columns")
                .private()
                .contains("drafts")
        );
        let expected_body = if private_answer {
            "Sent words"
        } else {
            "Answer-time words"
        };
        let expected_title = if private_answer {
            "Sent title"
        } else {
            "Public title"
        };
        let read = card_read(&server, "answer-source").await;
        let shown = read
            .questions
            .iter()
            .find(|q| q.node_id == question.id.as_str())
            .expect("question on card");
        assert_eq!(
            shown.body, expected_body,
            "private answer: {private_answer}"
        );
        assert_eq!(shown.title.as_deref(), Some(expected_title));
        let entry = entry_read(&server, &question.id).await;
        assert_eq!(entry.entry.entry.body, expected_body);
        let pending = pending_page(&rig, AGENT, None).await;
        let events = serde_json::to_string(&pending).expect("whole pending reply");
        assert!(
            events.contains(answer.id.as_str()),
            "the addressed answer must arrive: {events}"
        );
        if private_answer {
            for reply in [
                serde_json::to_string(&read).unwrap(),
                serde_json::to_string(&entry).unwrap(),
                events,
            ] {
                assert!(
                    !reply.contains("Answer-time words"),
                    "private text in whole reply: {reply}"
                );
            }
        }
    }
}

/// One page of `reader`'s pending items, as their own channel reads it.
async fn pending_page(rig: &Rig, reader: &str, limit: Option<u32>) -> BoardPendingOutput {
    rig.rival()
        .await
        .with_board_channel(crate::board_channel::BoardChannel::new(
            Duration::from_millis(1),
            Author::new(reader).expect("reader"),
            None,
        ))
        .run_board_pending(BoardPendingParams {
            limit,
            cursor: None,
        })
        .await
        .expect("pending")
}

/// Limit: a marked line naming the reader as added is a candidate that is never
/// eligible, so left unread at the limit it turns `total` to null. It tells the reader
/// only about their own name, and any other row never eligible gives the same null, as
/// the card held in Drafts shows. Without a limit the reader's total is a number.
#[tokio::test]
async fn private_era_pending_total_turns_null_on_a_marked_line_naming_the_reader_limit() {
    const NO_LINE: &str = "nolineheron";
    const HELD_CARD: &str = "heldcardheron";
    let rig = Rig::new().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    for key in ["pendingone", "pendingtwo"] {
        person
            .made(
                key,
                key,
                "ready",
                "text",
                &[BRIEFLY_ADDED, NO_LINE, HELD_CARD],
            )
            .await;
    }
    person
        .made("zheld", "Held", "drafts", "text", &[HELD_CARD])
        .await;
    person
        .made("picked", "Picked", "drafts", "text", &[KEPT])
        .await;
    person.send_to("picked", &[KEPT, BRIEFLY_ADDED]).await;
    person.send_to("picked", &[KEPT]).await;
    person.move_to("picked", "ready").await;

    let adding = lines_of(&rig, "picked", |change| {
        matches!(change, BoardChange::Recipients { added, .. } if added == &[BRIEFLY_ADDED])
    })
    .await;
    let [adding] = adding.as_slice() else {
        panic!("one line adding the reader: {adding:?}");
    };
    let stored = rig.witness.node(adding).await.expect("the line");
    assert_eq!(stored.body, CHANGED_WHO);
    assert!(
        stored.to.is_empty(),
        "the line goes to no one: {:?}",
        stored.to
    );
    let last_due = person.card("pendingtwo").await.id;
    assert!(
        last_due.as_str() < adding.as_str(),
        "candidates are read in id order, so the line is left unread at the limit"
    );

    let page = pending_page(&rig, BRIEFLY_ADDED, Some(1)).await;
    assert_eq!(page.items.len(), 1, "{page:?}");
    assert!(page.truncated, "{page:?}");
    assert_eq!(page.total, None, "{page:?}");

    let whole = pending_page(&rig, BRIEFLY_ADDED, None).await;
    assert_eq!(whole.total, Some(2), "the line is never an item: {whole:?}");

    // The same two due items, with nothing after them to leave unread.
    let control = pending_page(&rig, NO_LINE, Some(1)).await;
    assert_eq!(control.items.len(), 1, "{control:?}");
    assert!(control.truncated, "{control:?}");
    assert_eq!(control.total, Some(2), "{control:?}");

    // The same null from a row that holds no marked line.
    let held = pending_page(&rig, HELD_CARD, Some(1)).await;
    assert!(held.truncated, "{held:?}");
    assert_eq!(held.total, None, "{held:?}");
    let held_whole = pending_page(&rig, HELD_CARD, None).await;
    assert_eq!(held_whole.total, Some(2), "{held_whole:?}");
}

/// Limit: a title or text edit that also changes a file says only the title
/// or text words, so the line understates the write. It names no file.
#[tokio::test]
async fn private_era_title_or_text_edit_with_a_file_says_only_those_words_limit() {
    let rig = Rig::new().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    let cases = [
        ("title", Some(SENT_TITLE), None, EDITED_THE_TITLE),
        (
            "text",
            None,
            Some("new text"),
            hylla_work::PRIVATE_TEXT_WORDS,
        ),
        (
            "both",
            Some(SENT_TITLE),
            Some("new text"),
            EDITED_TITLE_AND_TEXT,
        ),
    ];
    for (key, title, body, words) in cases {
        person.made(key, OLD_TITLE, "drafts", "text", &[KEPT]).await;
        let note = person
            .comment(KEY, &format!("note-{key}"), "note", &[])
            .await;
        person
            .link_all(
                &rig,
                key,
                vec![hylla_work::NewLink {
                    key: "f".into(),
                    target: hylla_work::NewLinkTarget::Comment(note),
                }],
            )
            .await;
        let before = lines_of(&rig, key, |change| {
            matches!(change, BoardChange::Edited { .. })
        })
        .await;
        let card = person.card(key).await;
        let (_project, _path, link) = person
            .named_file_link(&rig, &format!("{key}.md"), key.as_bytes())
            .await;
        person
            .board
            .edit_with_links(
                &card,
                &Person::me(),
                title.map(str::to_owned),
                body.map(|text| format!("{text} [link](./ref/f)")),
                Some(hylla_work::ItemLinks {
                    links: vec![link],
                    names: rig.witness_settings.board_names().await.expect("names"),
                }),
                &person.limits,
            )
            .await
            .expect("the person edits and links a file");
        assert_eq!(
            person
                .work
                .attachments_of(&card.id)
                .await
                .expect("files")
                .len(),
            1,
            "{key}: the write attached the file"
        );
        let lines = lines_of(&rig, key, |change| {
            matches!(change, BoardChange::Edited { .. })
        })
        .await;
        let lines = lines
            .into_iter()
            .filter(|l| !before.contains(l))
            .collect::<Vec<_>>();
        let [line] = lines.as_slice() else {
            panic!("{key}: one edit line: {lines:?}");
        };
        let stored = rig.witness.node(line).await.expect("the stored line");
        assert_eq!(stored.body, words, "{key}");
    }
}

/// Limit: the mark hides the names on an
/// agent's read and does not remove them. They stay in the stored row, because
/// what a card took off is read back from them, as
/// `hylla_work::PRIVATE_RECIPIENTS_WORDS` says. An agent's route is what hides
/// them, so a route reading the change past `change_wire` would show them.
#[tokio::test]
async fn private_era_limit_marked_line_keeps_its_names_in_storage() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("held", "Held", "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("held", &[KEPT, BRIEFLY_ADDED]).await;
    person.move_to("held", "ready").await;
    let lines = lines_of(&rig, "held", recipients_edit).await;
    let [line] = lines.as_slice() else {
        panic!("one recipients line: {lines:?}");
    };
    assert_eq!(
        rig.witness
            .node(line)
            .await
            .expect("the stored line")
            .change,
        Some(BoardChange::Recipients {
            added: vec![BRIEFLY_ADDED.to_owned()],
            removed: vec![DROPPED.to_owned()],
        })
    );
    assert_eq!(
        line_read(&server, "held", line).await.1,
        Some(serde_json::json!({"action": "recipients"}))
    );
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
    assert_drafts_private(rig).await;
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

/// `Board::recipients` is private, so a later line's `to` is how it reads. A column
/// made public sends no card, so `Board::recipients` falls back on the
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
    assert_eq!(
        finished.answered.len(),
        2,
        "the two left for the pinned read"
    );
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

/// The agent tools that return a thread line or anything made from one, listed by
/// reading each tool's output type: `WorkEntryDto` sits in `CardDto`, in
/// `BoardEntryOutput` and in `BoardOutput` through `CardDto`. Search matches on a
/// line's text, pending lists the lines due, and history is the one read of a
/// card's versions. Channel delivery is no tool and is walked below too.
const LINE_ROUTES: [&str; 6] = [
    "hylla_board_entry_get",
    "hylla_board_get",
    "hylla_board_pending",
    "hylla_board_search",
    "hylla_card_get",
    "hylla_card_history",
];

/// The other board tools. None of their output types holds a thread line.
const NO_LINE_ROUTES: [&str; 28] = [
    "hylla_board_batch",
    "hylla_board_column_change",
    "hylla_board_columns",
    "hylla_board_embed_failed",
    "hylla_board_embed_retry",
    "hylla_board_name_remove",
    "hylla_board_purge_archived",
    "hylla_card_ack",
    "hylla_card_ack_batch",
    "hylla_card_archive",
    "hylla_card_ask",
    "hylla_card_attach",
    "hylla_card_batch",
    "hylla_card_children",
    "hylla_card_comment",
    "hylla_card_create",
    "hylla_card_delete",
    "hylla_card_edit",
    "hylla_card_move",
    "hylla_card_outcome",
    "hylla_card_outline",
    "hylla_card_patch",
    "hylla_card_pin",
    "hylla_card_reparent",
    "hylla_card_style",
    "hylla_card_unarchive",
    "hylla_question_answer",
    "hylla_question_ask",
];

/// Queue replies carry assignment records, not card or thread text.
/// `BoardNextOutput` serves next and available: scope and note come from the
/// assignment, and `QueueOfferDto` carries only a handover's ids and metadata.
/// Available can write a handover line, but does not return its words.
/// `BoardHolesOutput` carries findings and source ids, never source text; hidden
/// deleted rows carry only a close handle, kind and observation time.
/// `BoardQueueOutput` carries assignment fields and a card's key/version, not
/// its title, body or thread. Its note is the assignment's, not a comment.
/// `BoardAgentsOutput` carries names, agent records and, for the row each agent is on, a
/// card's key and title and the row's duty, only for a row the sight sees; never the row's
/// assignment id, state or rank, and never a thread line. The work crate's tests of
/// that read prove its sight on real files.
/// `queue_tools_hide_private_assignments_beside_visible_controls` exercises the
/// other four handlers on real files; the thread-line walk is not their output oracle.
const QUEUE_NO_LINE_ROUTES: [&str; 5] = [
    "hylla_board_agents",
    "hylla_board_available",
    "hylla_board_holes",
    "hylla_board_next",
    "hylla_board_queue",
];

/// A board tool nobody has sorted is a route the walk below may be missing.
#[test]
fn private_era_every_board_tool_is_sorted_for_the_route_walk() {
    let mut registered: Vec<&str> = crate::registry::wire_names()
        .filter(|name| {
            ["hylla_board_", "hylla_card_", "hylla_question_"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
        })
        .collect();
    registered.sort_unstable();
    let mut sorted: Vec<&str> = LINE_ROUTES
        .into_iter()
        .chain(NO_LINE_ROUTES)
        .chain(QUEUE_NO_LINE_ROUTES)
        .collect();
    sorted.sort_unstable();
    assert_eq!(registered, sorted);
}

/// A sorted name says nothing of a tool's output later on, so every routed tool of
/// any name is read: one whose output type holds a thread line must be a line route.
/// A line copied into another type is out of this guard's sight.
#[test]
fn private_era_every_tool_returning_a_thread_line_is_a_line_route() {
    let holding: Vec<String> = HyllaServer::combined_tool_router()
        .list_all()
        .iter()
        .filter(|tool| {
            // `BoardEntryDto` flattens the line, so the schema names only the outer type.
            let schema = serde_json::to_string(tool).expect("json");
            schema.contains("WorkEntryDto") || schema.contains("BoardEntryDto")
        })
        .map(|tool| tool.name.to_string())
        .collect();
    for route in ["hylla_board_entry_get", "hylla_board_get", "hylla_card_get"] {
        assert!(
            holding.iter().any(|name| name == route),
            "the guard must see {route}'s line in its schema: {holding:?}"
        );
    }
    for name in &holding {
        assert!(
            LINE_ROUTES.contains(&name.as_str()),
            "{name} returns a thread line and the walk does not read it"
        );
    }
}

const WALKED: &str = "walked";
/// The names only `WALKED`'s marked lines hold once it is sent.
const MARKED_NAMES: [&str; 2] = [DROPPED, BRIEFLY_ADDED];

fn assert_no_marked_name(route: &str, read: &str) {
    for name in MARKED_NAMES {
        assert!(!read.contains(name), "{route} returned {name}: {read}");
    }
}

/// `read` is a thread read: it holds none of the board-change `lines`, and no
/// marked name either.
fn assert_thread_holds_no_marked_line(route: &str, read: &str, lines: &[NodeId]) {
    for line in lines {
        assert!(
            !read.contains(line.as_str()),
            "{route} returned the history line {line}: {read}"
        );
    }
    assert_no_marked_name(route, read);
}

/// `read` returned every marked line, so its lack of a name is about those lines.
fn assert_reads_marked_lines_without_names(route: &str, read: &str, lines: &[NodeId]) {
    for line in lines {
        assert!(
            read.contains(line.as_str()),
            "{route} never returned {line}: {read}"
        );
    }
    assert!(read.contains(CHANGED_WHO), "{route}: {read}");
    assert_no_marked_name(route, read);
}

/// What each route gives a reader of a sent card with two marked lines. Every route
/// that returns a line must be seen returning it, and only then without a name.
#[tokio::test]
async fn private_era_no_agent_route_returns_a_marked_lines_names() {
    let mut rig = Rig::new().await;
    let orch = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made(WALKED, "Walked", "drafts", "text", &[DROPPED, KEPT])
        .await;
    person.send_to(WALKED, &[KEPT, BRIEFLY_ADDED]).await;
    person.send_to(WALKED, &[KEPT]).await;
    person.move_to(WALKED, "ready").await;
    let lines = lines_of(&rig, WALKED, recipients_edit).await;
    assert_eq!(lines.len(), 2, "the route under test wrote two lines");
    let mut stored = String::new();
    for line in &lines {
        let node = rig.witness.node(line).await.expect("the stored line");
        assert_eq!(
            node.body,
            hylla_work::PRIVATE_RECIPIENTS_WORDS,
            "{line} is marked"
        );
        assert!(node.to.is_empty(), "{line} is addressed to no one");
        assert_eq!(node.notify, Some(false), "{line} notifies no one");
        stored.push_str(&format!("{:?}", node.change));
    }
    for name in MARKED_NAMES {
        assert!(stored.contains(name), "the fixture stores {name}: {stored}");
    }

    let pinned = rig.rival().await.with_card_pin(
        CardPin::from_optional_parts(Some(WALKED.into()), Some(AGENT.into()))
            .expect("pin")
            .expect("bound"),
    );
    for (reader, server) in [("orch", &orch), ("a card-pinned agent", &pinned)] {
        let card = serde_json::to_string(&card_read(server, WALKED).await).expect("json");
        assert_thread_holds_no_marked_line(&format!("hylla_card_get for {reader}"), &card, &lines);
        for line in &lines {
            let entry = serde_json::to_string(&entry_read(server, line).await).expect("json");
            assert_reads_marked_lines_without_names(
                &format!("hylla_board_entry_get for {reader}"),
                &entry,
                std::slice::from_ref(line),
            );
        }
    }

    // The whole board and a named card take two paths through this tool.
    let whole = orch
        .run_board_get(BoardGetParams {
            include_threads: Some(true),
            ..Default::default()
        })
        .await
        .expect("the whole board");
    assert_thread_holds_no_marked_line(
        "hylla_board_get",
        &serde_json::to_string(&whole).expect("json"),
        &lines,
    );
    let named = orch
        .run_board_get(BoardGetParams {
            card_ids: Some(vec![WALKED.to_owned()]),
            include_threads: Some(true),
            ..Default::default()
        })
        .await
        .expect("one card by key");
    assert_thread_holds_no_marked_line(
        "hylla_board_get with card_ids",
        &serde_json::to_string(&named).expect("json"),
        &lines,
    );

    let history = read_history(&orch, WALKED).await;
    assert!(
        !history.versions.is_empty(),
        "history reaches the sent card"
    );
    assert!(history.withheld > 0, "the fixture has private versions");
    assert_reads_marked_lines_without_names(
        "hylla_card_history",
        &serde_json::to_string(&history).expect("json"),
        &lines,
    );

    // A board-change line is never a search match for an agent, by its words
    // or its names.
    let found = search_hits(&orch, WALKED, "Changed").await;
    assert!(
        !found
            .iter()
            .any(|(node, _)| lines.iter().any(|line| line.as_str() == node)),
        "search reaches a marked line by its words: {found:?}"
    );
    assert_no_marked_name(
        "hylla_board_search",
        &serde_json::to_string(&search(&orch, "Changed").await).expect("json"),
    );
    for name in MARKED_NAMES {
        let hits = search_hits(&orch, WALKED, name).await;
        assert!(hits.is_empty(), "search matched {name}: {hits:?}");
    }

    // A marked line goes to no one, so it is delivered to no one. Each reader is
    // still walked, the two its names mean included, for what else the card sends.
    for reader in [KEPT, DROPPED, BRIEFLY_ADDED] {
        let channel = || {
            crate::board_channel::BoardChannel::new(
                Duration::from_millis(1),
                Author::new(reader).expect("reader"),
                None,
            )
        };
        let pending = rig
            .rival()
            .await
            .with_board_channel(channel())
            .run_board_pending(BoardPendingParams::default())
            .await
            .expect("pending");
        let mut watcher = crate::board_channel::Watcher::start(
            channel(),
            Arc::new(
                WorkGraph::open_at(&rig.db_path, &rig.cascade)
                    .await
                    .expect("the channel's connection"),
            ),
            Some(
                SettingsDb::open(&rig.settings_path)
                    .await
                    .expect("the channel's settings"),
            ),
        );
        let events = watcher.poll().await.expect("poll");
        let on_walked = |card_id: &str| card_id == WALKED;
        assert_eq!(
            pending.items.iter().any(|i| on_walked(&i.card_id)),
            reader == KEPT,
            "pending for {reader}: {pending:?}"
        );
        assert_eq!(
            events.iter().any(|e| on_walked(&e.meta["card_id"])),
            reader == KEPT,
            "the channel for {reader}: {events:?}"
        );
        let pending = serde_json::to_string(&pending).expect("json");
        let events = format!("{events:?}");
        assert_no_marked_name("hylla_board_pending", &pending);
        assert_no_marked_name("channel delivery", &events);
        for line in &lines {
            assert!(
                !pending.contains(line.as_str()),
                "pending lists {line} for {reader}"
            );
            assert!(
                !events.contains(line.as_str()),
                "the channel delivers {line} to {reader}"
            );
        }
    }

    // A column turned public sends no card, so a line reaches agents with no move,
    // and both of the board read's paths must still read it without a name. Written
    // last, as this card's lines would add to what the routes above read.
    rig.make_private("secret", true).await;
    person
        .made("nomove", "No move", "secret", "text", &[DROPPED, KEPT])
        .await;
    person.send_to("nomove", &[KEPT, BRIEFLY_ADDED]).await;
    person.send_to("nomove", &[KEPT]).await;
    rig.make_private("secret", false).await;
    let unmoved = lines_of(&rig, "nomove", recipients_edit).await;
    assert_eq!(unmoved.len(), 2, "the route under test wrote two lines");
    assert_eq!(
        person.card("nomove").await.column.as_deref(),
        Some("secret"),
        "the card never moved"
    );
    let whole = orch
        .run_board_get(BoardGetParams {
            include_threads: Some(true),
            ..Default::default()
        })
        .await
        .expect("the whole board");
    assert_thread_holds_no_marked_line(
        "hylla_board_get, no move",
        &serde_json::to_string(&whole).expect("json"),
        &unmoved,
    );
    let named = orch
        .run_board_get(BoardGetParams {
            card_ids: Some(vec!["nomove".to_owned()]),
            include_threads: Some(true),
            ..Default::default()
        })
        .await
        .expect("one card by key");
    assert_thread_holds_no_marked_line(
        "hylla_board_get with card_ids, no move",
        &serde_json::to_string(&named).expect("json"),
        &unmoved,
    );
    assert_reads_marked_lines_without_names(
        "hylla_card_history, no move",
        &serde_json::to_string(&read_history(&orch, "nomove").await).expect("json"),
        &unmoved,
    );
}

/// A refusal as the wire carries it: its words and its data.
fn wire_refusal(refusal: impl Into<rmcp::ErrorData>) -> String {
    let wire: rmcp::ErrorData = refusal.into();
    format!(
        "{} {}",
        wire.message,
        serde_json::to_string(&wire.data).expect("json")
    )
}

/// All an agent is sent for one call, whichever way it went.
fn said<T: Serialize, E: Into<rmcp::ErrorData>>(outcome: Result<T, E>) -> String {
    match outcome {
        Ok(reply) => serde_json::to_string(&reply).expect("json"),
        Err(refusal) => wire_refusal(refusal),
    }
}

/// `said` less the id the caller named, so two replies compare in full.
fn less_named(said: &str, named: &NodeId) -> String {
    said.replace(named.as_str(), "<named>")
}

/// A question on `card`, as an agent asks it.
async fn asked_on_card(rig: &Rig, card: &NodeId, key: &str, words: &str) -> hylla_work::WorkNode {
    rig.witness
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Question,
                key: key.into(),
                author: Author::new(ASKER).expect("author"),
                body: words.into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.clone())],
        )
        .await
        .expect("question")
}

/// A question on the rig's public card.
async fn asked_in_public(rig: &Rig, key: &str, words: &str) -> hylla_work::WorkNode {
    let card = Person::of(rig).card(KEY).await;
    asked_on_card(rig, &card.id, key, words).await
}

/// The person's yes to removing `column`, which every removal has to name.
async fn yes_to_removing(rig: &Rig, column: &str) -> NodeId {
    let question = asked_in_public(
        rig,
        &format!("remove-{column}"),
        &format!("May I remove the column {column}?"),
    )
    .await;
    rig.witness
        .answer(&question, Person::me(), "yes")
        .await
        .expect("the person's yes")
        .id
}

async fn removing(
    server: &HyllaServer,
    column: &str,
    yes: &NodeId,
) -> Result<BoardColumnChangeOutput, CardToolError> {
    server
        .run_board_column_change(BoardColumnChangeParams {
            change: ColumnChangeWire::Remove {
                name: column.into(),
            },
            approved_by: yes.to_string(),
            author: ASKER.into(),
        })
        .await
}

async fn column_refusal(rig: &Rig, server: &HyllaServer, column: &str) -> String {
    let yes = yes_to_removing(rig, column).await;
    wire_refusal(
        removing(server, column, &yes)
            .await
            .expect_err("a column holding a card stays"),
    )
}

async fn declare_column(rig: &Rig, column: &str, private: bool) {
    rig.witness_settings
        .board_column_add(column, None)
        .await
        .expect("column");
    if private {
        rig.make_private(column, true).await;
    }
}

/// His yes was to removing a column, not to reading it, so the refusal says the
/// column is not empty and nothing of what fills it, how much included.
#[tokio::test]
async fn write_route_private_column_refusal_holds_no_title_key_or_count() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    declare_column(&rig, "hushedone", true).await;
    declare_column(&rig, "hushedmany", true).await;
    let held = [
        ("heldkeya", "heldtitlea", "hushedone"),
        ("heldkeyb", "heldtitleb", "hushedmany"),
        ("heldkeyc", "heldtitlec", "hushedmany"),
        ("heldkeyd", "heldtitled", "hushedmany"),
    ];
    for (key, title, column) in held {
        person.made(key, title, column, "text", &[KEPT]).await;
    }
    // An archived card holds its column too, and is as private as any other.
    person
        .board
        .archive(&person.card("heldkeyd").await, &Person::me(), true)
        .await
        .expect("archived");

    let one = column_refusal(&rig, &orch, "hushedone").await;
    let many = column_refusal(&rig, &orch, "hushedmany").await;
    for refusal in [&one, &many] {
        assert!(refusal.contains("column-not-empty"), "{refusal}");
        for (key, title, _) in held {
            let id = person.card(key).await.id;
            assert!(!refusal.contains(title), "{title} in {refusal}");
            assert!(!refusal.contains(key), "{key} in {refusal}");
            assert!(!refusal.contains(id.as_str()), "{id} in {refusal}");
        }
    }
    assert_eq!(
        one.replace("hushedone", "<column>"),
        many.replace("hushedmany", "<column>"),
        "one card and three read alike"
    );
}

/// On a column agents can see, the refusal still names what to move first.
#[tokio::test]
async fn write_route_control_public_column_refusal_names_its_cards() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    declare_column(&rig, "openplace", false).await;
    person
        .made("seenkey", "seentitlewren", "openplace", "text", &[KEPT])
        .await;
    let refusal = column_refusal(&rig, &orch, "openplace").await;
    assert!(refusal.contains("column-not-empty"), "{refusal}");
    assert!(
        refusal.contains(
            "the column openplace still holds a card: “seentitlewren”. \
             Move or archive and delete them first; nothing was removed"
        ),
        "{refusal}"
    );
}

/// An agent told a private column is not empty cannot empty it, and the yes it
/// holds went when it claimed it: a retry after the person empties the column is
/// refused as spent. So the words send it back to the person, for a new yes, and
/// that new yes is what removes the column.
#[tokio::test]
async fn write_route_private_column_refusal_sends_the_agent_back_for_a_new_yes() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    declare_column(&rig, "hushedspent", true).await;
    person
        .made("spentheld", "Held", "hushedspent", "text", &[KEPT])
        .await;
    let yes = yes_to_removing(&rig, "hushedspent").await;
    let refusal = wire_refusal(
        removing(&orch, "hushedspent", &yes)
            .await
            .expect_err("a column holding a card stays"),
    );
    for words in [
        "Ask the person to empty it",
        "a new yes",
        "this one is spent",
    ] {
        assert!(refusal.contains(words), "{words} not in {refusal}");
    }

    person.move_to("spentheld", "ready").await;
    let spent = wire_refusal(
        removing(&orch, "hushedspent", &yes)
            .await
            .expect_err("the refused removal spent the yes"),
    );
    assert!(spent.contains("approval-used"), "{spent}");

    let again = asked_in_public(
        &rig,
        "remove-hushedspent-again",
        "May I remove the column hushedspent?",
    )
    .await;
    let fresh = rig
        .witness
        .answer(&again, Person::me(), "yes")
        .await
        .expect("the person's new yes")
        .id;
    removing(&orch, "hushedspent", &fresh)
        .await
        .expect("the empty column goes on a new yes");
}

/// Limit: "not empty" itself stays. A removal has to refuse a column that holds a
/// card, so an agent holding his yes learns the column holds at least one, and the
/// empty column beside it shows what the refusal tells apart.
#[tokio::test]
async fn write_route_limit_private_column_refusal_still_says_not_empty() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    declare_column(&rig, "hushedheld", true).await;
    declare_column(&rig, "hushedbare", true).await;
    person
        .made("limitheld", "Held", "hushedheld", "text", &[KEPT])
        .await;
    let refusal = column_refusal(&rig, &orch, "hushedheld").await;
    assert!(refusal.contains("column-not-empty"), "{refusal}");
    let yes = yes_to_removing(&rig, "hushedbare").await;
    removing(&orch, "hushedbare", &yes)
        .await
        .expect("an empty private column goes");
}

/// `hylla_card_delete`'s arguments for `key` as the caller reads it now.
async fn delete_params(server: &HyllaServer, key: &str) -> CardDeleteParams {
    let read = card_read(server, key).await;
    let mut thread: Vec<String> = read
        .comments
        .iter()
        .chain(&read.outcomes)
        .map(|entry| entry.node_id.clone())
        .collect();
    for question in &read.questions {
        thread.push(question.node_id.clone());
        thread.extend(question.answers.iter().map(|a| a.node_id.clone()));
    }
    CardDeleteParams {
        card_key: key.into(),
        version: read.version,
        thread,
    }
}

async fn delete_refusal(server: &HyllaServer, key: &str) -> String {
    wire_refusal(
        server
            .run_card_delete(delete_params(server, key).await)
            .await
            .expect_err("a card something refers to stays"),
    )
}

/// A public card, with the card `by` linking to it.
async fn linked_from(rig: &Rig, card: &str, by: &str, by_column: &str) -> NodeId {
    let person = Person::of(rig);
    person.made(card, card, "ready", "text", &[KEPT]).await;
    person.made(by, by, by_column, "text", &[KEPT]).await;
    let target = person.card(card).await.id;
    person.link_a_card(rig, by, &target).await;
    target
}

/// A public card, with the card `child` under it.
async fn parent_of(rig: &Rig, card: &str, child: &str, child_column: &str) -> NodeId {
    let person = Person::of(rig);
    person.made(card, card, "ready", "text", &[KEPT]).await;
    person
        .made(child, child, child_column, "text", &[KEPT])
        .await;
    let parent = person.card(card).await.id;
    person.put_under(child, &parent).await;
    parent
}

/// The refusal has to exist, but what holds the card is the person's. A private
/// link and a private child read alike, so neither says which it was. With nothing
/// visible to name, the reply can only be fixed words: something the caller cannot
/// see refers to this card, and nothing was deleted.
#[tokio::test]
async fn write_route_delete_refusal_names_no_private_referrer() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    let linked = linked_from(&rig, "dellinked", "hiddenlinker", "drafts").await;
    let parent = parent_of(&rig, "delparent", "hiddenchild", "drafts").await;

    let by_link = delete_refusal(&orch, "dellinked").await;
    let by_child = delete_refusal(&orch, "delparent").await;
    for (refusal, hidden) in [(&by_link, "hiddenlinker"), (&by_child, "hiddenchild")] {
        let id = person.card(hidden).await.id;
        assert!(!refusal.contains(hidden), "{hidden} in {refusal}");
        assert!(!refusal.contains(id.as_str()), "{id} in {refusal}");
    }
    assert_eq!(
        less_named(&by_link, &linked).replace("dellinked", "<named>"),
        less_named(&by_child, &parent).replace("delparent", "<named>"),
    );
}

/// A hidden referrer beside a seen one changes nothing the caller reads, so the
/// refusal says nothing it could compare with another card's.
#[tokio::test]
async fn write_route_delete_refusal_reads_the_same_with_a_hidden_referrer_beside_a_seen_one() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    let both = parent_of(&rig, "delboth", "seenbeside", "ready").await;
    let seen_only = parent_of(&rig, "delseen", "seenalone", "ready").await;
    person
        .made("hiddenbeside", "Hidden", "drafts", "text", &[KEPT])
        .await;
    person.put_under("hiddenbeside", &both).await;

    let beside = delete_refusal(&orch, "delboth").await;
    let alone = delete_refusal(&orch, "delseen").await;
    let hidden = person.card("hiddenbeside").await.id;
    assert!(!beside.contains(hidden.as_str()), "{beside}");
    let seen = person.card("seenbeside").await.id;
    assert!(
        beside.contains(seen.as_str()),
        "the seen one is named: {beside}"
    );
    let other = person.card("seenalone").await.id;
    assert_eq!(
        less_named(&beside, &both).replace(seen.as_str(), "<seen>"),
        less_named(&alone, &seen_only).replace(other.as_str(), "<seen>"),
    );
}

/// A referrer an agent can read is what it must deal with first, so it stays named.
#[tokio::test]
async fn write_route_control_delete_refusal_names_a_public_referrer() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    linked_from(&rig, "dellinkedopen", "seenlinker", "ready").await;
    parent_of(&rig, "delparentopen", "seenchild", "ready").await;
    let by_link = delete_refusal(&orch, "dellinkedopen").await;
    let by_child = delete_refusal(&orch, "delparentopen").await;
    let linker = person.card("seenlinker").await.id;
    let child = person.card("seenchild").await.id;
    assert!(by_link.contains(linker.as_str()), "{by_link}");
    assert!(by_child.contains(child.as_str()), "{by_child}");
}

/// Limit: "something unseen refers to this" stays. A delete must not break a
/// private link, so an agent can tell a card with a hidden referrer from one with
/// none. It learns that one bit, and only by asking to delete.
#[tokio::test]
async fn write_route_limit_delete_stays_refused_by_an_unseen_referrer() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    linked_from(&rig, "delkept", "hiddenkeeper", "drafts").await;
    person
        .made("delfree", "Free", "ready", "text", &[KEPT])
        .await;
    delete_refusal(&orch, "delkept").await;
    assert_eq!(card_read(&orch, "delkept").await.card_id, "delkept");
    orch.run_card_delete(delete_params(&orch, "delfree").await)
        .await
        .expect("nothing refers to it");
}

/// Limit: a default taken off a card has to stay off every later write that names
/// no one, and that write's `to` is readable. So an agent comparing it with another
/// card's learns a name was dropped, though no line names it.
#[tokio::test]
async fn write_route_limit_unpicked_to_differs_by_a_default_taken_off() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    declare_the_defaults(&rig).await;
    sent_with_a_default_taken_off(&rig, "off", "ready").await;
    sent_with_no_default_taken_off(&rig, "control", "ready").await;
    let person = Person::of(&rig);
    let mut read = Vec::new();
    for key in ["off", "control"] {
        let to = unpicked_on(&rig, key, None).await;
        let to: Vec<&str> = to.iter().map(String::as_str).collect();
        let line = person
            .comment(key, &format!("unpicked-{key}"), "An unpicked note.", &to)
            .await;
        let entry = entry_read(&orch, &line).await.entry.entry;
        read.push(entry.to);
    }
    assert_eq!(read[0], [STILL_ON]);
    assert_eq!(read[1], [STILL_ON, TAKEN_OFF]);
}

/// The columns a card passed through before it was sent, and its places there.
const HUSHED_COLUMN: &str = "hushedheron";
const HUSHED_LABEL: &str = "Hushedlabel";

fn private_era_move(change: &BoardChange) -> bool {
    matches!(
        change,
        BoardChange::Moved {
            revealed: false,
            ..
        } | BoardChange::Reordered { .. }
    )
}

/// Where a draft went among the person's own columns is as much theirs as what it
/// said, and the line that sends it straight from one says only where it went. The
/// store keeps both for the person's own routes.
#[tokio::test]
async fn write_route_private_era_moves_hold_no_column_or_place() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    rig.witness_settings
        .board_column_add(HUSHED_COLUMN, Some(HUSHED_LABEL))
        .await
        .expect("column");
    rig.make_private(HUSHED_COLUMN, true).await;
    let person = Person::of(&rig);
    person
        .made("sentcard", "Sent", "drafts", "text", &[KEPT])
        .await;
    person
        .made("neighbour", "Beside it", HUSHED_COLUMN, "text", &[KEPT])
        .await;
    person.move_to("sentcard", HUSHED_COLUMN).await;
    person
        .board
        .place_outcome(
            &person.card("sentcard").await,
            &Person::me(),
            HUSHED_COLUMN,
            Some(1),
        )
        .await
        .expect("reordered");
    person.move_to("sentcard", "ready").await;

    let lines = lines_of(&rig, "sentcard", private_era_move).await;
    assert_eq!(lines.len(), 2, "the route under test wrote two lines");
    let mut stored = String::new();
    for line in &lines {
        let node = rig.witness.node(line).await.expect("line");
        stored.push_str(&serde_json::to_string(&node.change).expect("json"));
    }
    assert!(stored.contains(HUSHED_COLUMN), "the fixture: {stored}");
    assert!(stored.contains("\"position\":1"), "the fixture: {stored}");

    let sent = lines_of(&rig, "sentcard", |change| {
        matches!(change, BoardChange::Moved { revealed: true, .. })
    })
    .await;
    assert_eq!(sent.len(), 1, "one line sent it");
    let stored_send = rig.witness.node(&sent[0]).await.expect("line").change;
    assert!(
        matches!(&stored_send, Some(BoardChange::Moved { from, .. }) if from == HUSHED_COLUMN),
        "the fixture sends straight from a private column that is not Drafts: {stored_send:?}"
    );
    let (body, change) = line_read(&orch, "sentcard", &sent[0]).await;
    assert_eq!(body, "Moved to Ready.");
    let change = change.expect("a line records its change");
    assert_eq!(change.get("to"), Some(&serde_json::json!("ready")));
    assert!(change.get("from").is_none(), "{change}");
    assert_eq!(change.get("hidden"), Some(&serde_json::json!(["from"])));

    for line in &lines {
        let (body, change) = line_read(&orch, "sentcard", line).await;
        assert_eq!(body, hylla_work::PRIVATE_MOVE_WORDS);
        let recorded = serde_json::to_string(&change).expect("json");
        for word in [HUSHED_COLUMN, HUSHED_LABEL, "drafts", "Drafts", "place"] {
            assert!(!body.contains(word), "{word} in the words: {body}");
            assert!(!recorded.contains(word), "{word} in the change: {recorded}");
        }
        let place = change.as_ref().and_then(|c| c.get("position"));
        assert!(
            place.is_none_or(serde_json::Value::is_null),
            "a place in the change: {recorded}"
        );
    }
    let all = agent_reads(&orch, "sentcard", &lines).await;
    assert!(!all.contains(HUSHED_COLUMN), "{all}");
    assert!(!all.contains(HUSHED_LABEL), "{all}");
    for word in [HUSHED_COLUMN, HUSHED_LABEL] {
        let hits = search_hits(&orch, "sentcard", word).await;
        assert!(hits.is_empty(), "search matched {word}: {hits:?}");
    }
}

/// Moves among columns agents can see keep every word, so the test above cannot
/// pass by a line losing its words everywhere.
#[tokio::test]
async fn write_route_control_public_moves_keep_their_words() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let settings = &rig.witness_settings;
    settings
        .board_column_add("openone", Some("Onelabel"))
        .await
        .expect("column");
    settings
        .board_column_add("opentwo", Some("Twolabel"))
        .await
        .expect("column");
    let person = Person::of(&rig);
    person
        .made("publiccard", "Public", "openone", "text", &[KEPT])
        .await;
    person
        .made("publicbeside", "Beside it", "opentwo", "text", &[KEPT])
        .await;
    person.move_to("publiccard", "opentwo").await;
    person
        .board
        .place_outcome(
            &person.card("publiccard").await,
            &Person::me(),
            "opentwo",
            Some(1),
        )
        .await
        .expect("reordered");
    let lines = lines_of(&rig, "publiccard", private_era_move).await;
    assert_eq!(lines.len(), 2, "{lines:?}");
    let mut read = Vec::new();
    for line in &lines {
        read.push(line_read(&orch, "publiccard", line).await);
    }
    // Thread lines come back in id order, which is not the order they were written.
    let of = |words: &str| {
        read.iter()
            .find(|(body, _)| body == words)
            .unwrap_or_else(|| panic!("no line says {words}: {read:?}"))
            .1
            .clone()
            .expect("a line records its change")
    };
    let moved = of("Moved from Onelabel to Twolabel.").to_string();
    assert!(
        moved.contains("openone") && moved.contains("opentwo"),
        "{moved}"
    );
    let reordered = of("Moved to place 2 in Twolabel.");
    assert_eq!(reordered.get("position"), Some(&serde_json::json!(1)));
}

/// A marked move line's stored row can hold a word its reply leaves out, and the line
/// is the card's history, so no search reaches it, for any word. A plain comment in
/// the same words hides nothing and keeps its score, which tells the two apart on one
/// board.
#[tokio::test]
async fn write_route_private_move_line_is_never_reached_beside_a_plain_comment_in_its_words() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    declare_column(&rig, HUSHED_COLUMN, true).await;
    let person = Person::of(&rig);
    person
        .made("scored", "Scored", "drafts", "text", &[KEPT])
        .await;
    person.move_to("scored", HUSHED_COLUMN).await;
    person.move_to("scored", "ready").await;
    let lines = lines_of(&rig, "scored", private_era_move).await;
    let [line] = lines.as_slice() else {
        panic!("one line among the private columns: {lines:?}");
    };
    assert_eq!(
        rig.witness.node(line).await.expect("the line").body,
        hylla_work::PRIVATE_MOVE_WORDS,
        "the fixture"
    );
    person
        .made("plainscored", "Plain", "ready", "text", &[KEPT])
        .await;
    let plain = person
        .comment(
            "plainscored",
            "plainscorednote",
            hylla_work::PRIVATE_MOVE_WORDS,
            &[KEPT],
        )
        .await;
    assert_eq!(
        rig.witness.node(&plain).await.expect("the comment").change,
        None,
        "the fixture is a plain comment"
    );

    let reply = search(&orch, "while").await;
    assert!(score_of(&reply, &plain) > 0.0, "{reply:?}");
    assert!(
        !reaches(&reply, line),
        "an agent's search reads no board-change line: {reply:?}"
    );
    assert!(person_score(&rig, "while", &plain).await > 0.0);
    assert!(
        !person_reaches(&rig, "while", line).await,
        "the person's search reads no board-change line"
    );
}

/// The one line recording `key`'s move to the column a decision sends it to.
async fn settle_line_of(rig: &Rig, key: &str) -> (NodeId, String, String) {
    let done = hylla_work::settings_request::decided_column(&rig.witness_settings)
        .await
        .expect("the decided column");
    let label = hylla_work::board_columns(&rig.witness_settings)
        .await
        .expect("columns")
        .shown(&done);
    let lines = lines_of(
        rig,
        key,
        |change| matches!(change, BoardChange::Moved { to, .. } if *to == done),
    )
    .await;
    let [line] = lines.as_slice() else {
        panic!("one line took {key} to {done}: {lines:?}");
    };
    (line.clone(), done, label)
}

async fn denied(rig: &Rig, question: &NodeId) {
    hylla_work::settings_request::decide(
        &rig.witness,
        &rig.witness_settings,
        question,
        &Person::me(),
        hylla_settings::SettingsDecision::Deny { comment: None },
        Vec::new(),
    )
    .await
    .expect("the person decides");
}

/// Nothing refuses a settings decision on a card in the person's own column, so its
/// line records that column. The words mark it and the reply leaves it out, as they
/// do for the line sending a card, and the store keeps it for the person.
#[tokio::test]
async fn write_route_settle_line_from_a_private_column_hides_its_source() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    rig.witness_settings
        .board_column_add(HUSHED_COLUMN, Some(HUSHED_LABEL))
        .await
        .expect("column");
    rig.make_private(HUSHED_COLUMN, true).await;
    let person = Person::of(&rig);
    person
        .made("settled", "Settled", "backlog", "text", &[KEPT])
        .await;
    let question = asked_on(&rig, "settled").await;
    person.move_to("settled", "drafts").await;
    person.move_to("settled", HUSHED_COLUMN).await;
    denied(&rig, &question.id).await;

    let (line, done, label) = settle_line_of(&rig, "settled").await;
    let stored = rig.witness.node(&line).await.expect("line");
    assert!(
        matches!(&stored.change, Some(BoardChange::Moved { from, .. }) if from == HUSHED_COLUMN),
        "the store keeps it for the person: {:?}",
        stored.change
    );
    let (body, change) = line_read(&orch, "settled", &line).await;
    assert_eq!(
        body,
        format!(
            "{} Denied. Moved to {label}.",
            hylla_work::PRIVATE_SETTLE_WORDS
        )
    );
    let change = change.expect("a line records its change");
    assert!(change.get("from").is_none(), "{change}");
    assert_eq!(change.get("to"), Some(&serde_json::json!(done)));
    assert_eq!(change.get("hidden"), Some(&serde_json::json!(["from"])));

    for word in [HUSHED_COLUMN, HUSHED_LABEL] {
        assert!(!body.contains(word), "{word} in the words: {body}");
        let hits = search_hits(&orch, "settled", word).await;
        assert!(hits.is_empty(), "search matched {word}: {hits:?}");
    }
    // The words above say "Decided", and a plain comment saying the same is found
    // with a real score; no search reaches the line by them, since it is the card's
    // history.
    person
        .made("settledplain", "Plain", "ready", "text", &[KEPT])
        .await;
    let plain = person
        .comment(
            "settledplain",
            "settledplainnote",
            hylla_work::PRIVATE_SETTLE_WORDS,
            &[KEPT],
        )
        .await;
    let reply = search(&orch, "decided").await;
    assert!(score_of(&reply, &plain) > 0.0, "{reply:?}");
    assert!(!reaches(&reply, &line), "{reply:?}");
    assert!(person_score(&rig, "decided", &plain).await > 0.0);
    assert!(!person_reaches(&rig, "decided", &line).await);
}

/// A decision on a card agents can see keeps every word and field, so the test above
/// cannot pass by the line losing them everywhere.
#[tokio::test]
async fn write_route_control_settle_line_from_a_public_column_keeps_its_words() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    person
        .made("settledopen", "Settled", "backlog", "text", &[KEPT])
        .await;
    let question = asked_on(&rig, "settledopen").await;
    denied(&rig, &question.id).await;

    let (line, _, label) = settle_line_of(&rig, "settledopen").await;
    let (body, change) = line_read(&orch, "settledopen", &line).await;
    assert_eq!(body, format!("Denied. Moved to {label}."));
    let change = change.expect("a line records its change");
    assert_eq!(change.get("from"), Some(&serde_json::json!("backlog")));
    assert!(change.get("hidden").is_none(), "{change}");
}

/// Where a decision sends a card can be the person's own column too, and then the
/// line outlives both: it says what any other move between such columns says.
#[tokio::test]
async fn write_route_settle_line_between_private_columns_holds_no_column() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("settledshut", "Settled", "backlog", "text", &[KEPT])
        .await;
    let question = asked_on(&rig, "settledshut").await;
    person.move_to("settledshut", "drafts").await;
    let done = hylla_work::settings_request::decided_column(&rig.witness_settings)
        .await
        .expect("the decided column");
    rig.make_private(&done, true).await;
    denied(&rig, &question.id).await;
    rig.make_private(&done, false).await;

    let (line, _, label) = settle_line_of(&rig, "settledshut").await;
    let (body, change) = line_read(&orch, "settledshut", &line).await;
    assert_eq!(body, hylla_work::PRIVATE_MOVE_WORDS);
    assert!(!body.contains(&label), "{body}");
    let change = change.expect("a line records its change");
    for field in ["from", "to"] {
        assert!(change.get(field).is_none(), "{field} in {change}");
    }
}

/// The line a card goes into the person's column on is the notice agents are ruled
/// to get, so it keeps its two ends. Where the person put it there is theirs: it is
/// not in the words, not in an agent's reply, and stays stored for them.
#[tokio::test]
async fn write_route_going_in_line_keeps_its_ends_and_holds_no_place() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("goingin", "Going in", "ready", "text", &[KEPT])
        .await;
    person
        .made("goinginbeside", "Beside it", "drafts", "text", &[KEPT])
        .await;
    person
        .board
        .place_outcome(
            &person.card("goingin").await,
            &Person::me(),
            "drafts",
            Some(1),
        )
        .await
        .expect("into the person's column at a place");
    person.move_to("goingin", "ready").await;

    let lines = lines_of(&rig, "goingin", |change| {
        matches!(
            change,
            BoardChange::Moved {
                concealed: true,
                ..
            }
        )
    })
    .await;
    let [line] = lines.as_slice() else {
        panic!("one going-in line: {lines:?}");
    };
    let stored = rig.witness.node(line).await.expect("line");
    assert!(
        matches!(
            &stored.change,
            Some(BoardChange::Moved {
                position: Some(1),
                ..
            })
        ),
        "the store keeps the place: {:?}",
        stored.change
    );
    let (body, change) = line_read(&orch, "goingin", line).await;
    assert_eq!(body, "Moved from Ready to Drafts.");
    let change = change.expect("a line records its change");
    assert_eq!(change.get("from"), Some(&serde_json::json!("ready")));
    assert_eq!(change.get("to"), Some(&serde_json::json!("drafts")));
    assert!(change.get("position").is_none(), "{change}");
    assert_eq!(change.get("hidden"), Some(&serde_json::json!(["position"])));
}

/// With no place set there is nothing to leave out, so the line reads as it always
/// did, field for field and byte for byte.
#[tokio::test]
async fn write_route_control_going_in_line_with_no_place_keeps_every_field() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("goingbare", "Going in", "ready", "text", &[KEPT])
        .await;
    person.move_to("goingbare", "drafts").await;
    person.move_to("goingbare", "ready").await;
    let lines = lines_of(&rig, "goingbare", |change| {
        matches!(
            change,
            BoardChange::Moved {
                concealed: true,
                ..
            }
        )
    })
    .await;
    let [line] = lines.as_slice() else {
        panic!("one going-in line: {lines:?}");
    };
    let (body, change) = line_read(&orch, "goingbare", line).await;
    assert_eq!(body, "Moved from Ready to Drafts.");
    let change = change.expect("a line records its change");
    assert_eq!(change.get("from"), Some(&serde_json::json!("ready")));
    assert!(change.get("hidden").is_none(), "{change}");
}

/// A private column's order row has a guessable id and no card, and what it says of
/// that column is not an agent's: both routes read it as an id that never was, and
/// no edge lands on it.
#[tokio::test]
async fn write_route_private_order_row_replies_as_missing() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    declare_column(&rig, HUSHED_COLUMN, true).await;
    let person = Person::of(&rig);
    person
        .made("orderedone", "One", HUSHED_COLUMN, "text", &[KEPT])
        .await;
    person
        .made("orderedtwo", "Two", HUSHED_COLUMN, "text", &[KEPT])
        .await;
    person
        .board
        .place_outcome(
            &person.card("orderedone").await,
            &Person::me(),
            HUSHED_COLUMN,
            Some(0),
        )
        .await
        .expect("reordered");
    let order = rig
        .witness
        .id_for(WorkNodeKind::Order, &format!("column-{HUSHED_COLUMN}"))
        .expect("id");
    assert_eq!(
        rig.witness
            .column_order(HUSHED_COLUMN)
            .await
            .expect("read")
            .expect("the fixture wrote the row")
            .id,
        order,
        "the guess is the row's id"
    );
    let never = rig
        .witness
        .id_for(WorkNodeKind::Order, "column-neverusedorder")
        .expect("id");
    assert_eq!(
        approved_by_reply(&orch, &order).await,
        approved_by_reply(&orch, &never).await
    );
    let question = asked_in_public(&rig, "refs-order", "Which?").await.id;
    let hidden = work_ref_replies(&orch, &order, &question).await;
    let missing = work_ref_replies(&orch, &never, &question).await;
    assert_eq!(hidden, missing);
    for (route, reply) in &hidden {
        assert!(reply.contains("ref-not-found"), "{route}: {reply}");
    }
}

/// Limit: a row on no card is seen, as a public column's order row is here, so a
/// route naming one says what kind it is and a ref to it lands. This also shows the
/// test above reaches a real reply and is not missing for some other reason.
#[tokio::test]
async fn write_route_limit_public_order_row_says_its_kind_and_takes_a_ref() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    declare_column(&rig, "openorder", false).await;
    let person = Person::of(&rig);
    person
        .made("openedone", "One", "openorder", "text", &[KEPT])
        .await;
    person
        .made("openedtwo", "Two", "openorder", "text", &[KEPT])
        .await;
    person
        .board
        .place_outcome(
            &person.card("openedone").await,
            &Person::me(),
            "openorder",
            Some(0),
        )
        .await
        .expect("reordered");
    let order = rig
        .witness
        .id_for(WorkNodeKind::Order, "column-openorder")
        .expect("id");
    let never = rig
        .witness
        .id_for(WorkNodeKind::Order, "column-neverusedorder")
        .expect("id");
    assert_ne!(
        approved_by_reply(&orch, &order).await,
        approved_by_reply(&orch, &never).await
    );
    let made = orch
        .run_card_create(CardCreateParams {
            author: ASKER.into(),
            column: "ready".into(),
            title: "Refers".into(),
            body: "text".into(),
            work_refs: vec![order.to_string()],
            ..Default::default()
        })
        .await;
    assert!(made.is_ok(), "{}", said(made));
}

/// All an agent is told when it names `id` as its approval, less `id`.
async fn approved_by_reply(orch: &HyllaServer, id: &NodeId) -> String {
    less_named(&said(removing(orch, "secret", id).await), id)
}

/// `id` answers as itself while its card is public, so the assert after the move
/// cannot pass by this route never reaching the row. In the person's column it
/// answers as an id that never was.
async fn assert_private_row_reads_as_missing(
    rig: &Rig,
    orch: &HyllaServer,
    key: &str,
    id: &NodeId,
) {
    let never = rig
        .witness
        .id_for(WorkNodeKind::Answer, "neverusedapproval")
        .expect("id");
    let missing = approved_by_reply(orch, &never).await;
    assert_ne!(approved_by_reply(orch, id).await, missing, "{id} in public");
    Person::of(rig).move_to(key, "drafts").await;
    assert_eq!(
        approved_by_reply(orch, id).await,
        missing,
        "{id} in private"
    );
}

#[tokio::test]
async fn write_route_approved_by_answers_alike_for_a_file_on_a_private_card() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("filedrow", "Filed", "ready", "text", &[KEPT])
        .await;
    let _project = person.link_a_file(&rig, "filedrow").await;
    let card = person.card("filedrow").await.id;
    let files = rig.witness.attachments_of(&card).await.expect("files");
    let [file] = files.as_slice() else {
        panic!("one stored file: {files:?}");
    };
    assert_private_row_reads_as_missing(&rig, &orch, "filedrow", &file.id).await;
}

/// A receipt hangs on what it acknowledges, a card or an entry on one.
#[tokio::test]
async fn write_route_approved_by_answers_alike_for_a_receipt_on_a_private_card() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    let reader = Author::new(AGENT).expect("author");
    person
        .made("ackedcard", "Acked", "ready", "text", &[AGENT])
        .await;
    let card = person.card("ackedcard").await.id;
    let of_card = rig
        .witness
        .record_receipt(&card, &reader, hylla_work::ReceiptStage::Received)
        .await
        .expect("receipt")
        .id;
    person
        .made("ackedline", "Acked", "ready", "text", &[AGENT])
        .await;
    let line = person
        .comment("ackedline", "ackedlinenote", "A note.", &[AGENT])
        .await;
    let of_line = rig
        .witness
        .record_receipt(&line, &reader, hylla_work::ReceiptStage::Received)
        .await
        .expect("receipt")
        .id;
    assert_private_row_reads_as_missing(&rig, &orch, "ackedcard", &of_card).await;
    assert_private_row_reads_as_missing(&rig, &orch, "ackedline", &of_line).await;
}

/// `hylla_card_ack` answers alike on both board-file formats: the first ack
/// records, a second writes nothing and gives the same receipt id and time,
/// and both formats give the same id for the same item. A Compact file keeps
/// the receipt in its table and holds no receipt node.
#[tokio::test]
async fn card_ack_answers_alike_on_both_formats() {
    let mut ids = Vec::new();
    for format in BOARD_FORMATS {
        let rig = Rig::new_as(format).await;
        let person = Person::of(&rig);
        person
            .made("ackboth", "Acked", "ready", "text", &[AGENT])
            .await;
        let line = person
            .comment("ackboth", "ackbothnote", "A note.", &[AGENT])
            .await;
        let reader = rig
            .rival()
            .await
            .with_board_channel(crate::board_channel::BoardChannel::new(
                Duration::from_millis(1),
                Author::new(AGENT).expect("reader"),
                None,
            ));
        let ack = || CardAckParams {
            card_key: "ackboth".to_owned(),
            item_id: line.to_string(),
        };
        let first = reader.run_card_ack(ack()).await.expect("first ack");
        let again = reader.run_card_ack(ack()).await.expect("second ack");
        assert!(first.written, "{format}: the first ack records");
        assert!(!again.written, "{format}: the second writes nothing");
        assert_eq!(again.receipt_id, first.receipt_id, "{format}");
        assert_eq!(again.at, first.at, "{format}: the first time stays");
        let receipt = super::super::search::parse_node_id(first.receipt_id.clone());
        let stored = rig
            .witness
            .storage()
            .get_node(
                &hylla_model::Scope::Artifact(
                    hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
                ),
                &receipt,
            )
            .await;
        match format {
            BoardFormat::Legacy => assert!(stored.is_ok(), "{format}: {stored:?}"),
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
            BoardFormat::Compact => assert!(
                matches!(
                    stored,
                    Err(hylla_storage::StorageError::NodeNotFound { .. })
                ),
                "{format}: no receipt node: {stored:?}"
            ),
        }
        ids.push(first.receipt_id);
    }
    assert_eq!(ids[0], ids[1], "one receipt id on both formats");
}

/// A draft is the person's alone wherever it was written for, so it reads as missing
/// on a card agents can see, on both routes that take an id.
#[tokio::test]
async fn write_route_a_person_draft_replies_as_missing() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    person
        .made("drafted", "Drafted", "ready", "text", &[KEPT])
        .await;
    let card = person.card("drafted").await.id;
    rig.witness
        .draft_save(
            &hylla_work::DraftTarget::Comment { card: card.clone() },
            hylla_work::DraftText {
                text: "draftwordmarmot".into(),
                ..Default::default()
            },
            None,
            &person.limits,
        )
        .await
        .expect("saved");
    // A draft's id follows from what it is written for, one per target.
    let draft = rig
        .witness
        .id_for(
            WorkNodeKind::Draft,
            &format!(
                "comment.{}",
                card.as_str()
                    .replace('%', "%25")
                    .replace('/', "%2F")
                    .replace('.', "%2E")
            ),
        )
        .expect("id");
    assert_eq!(
        rig.witness.node(&draft).await.expect("the row").kind,
        WorkNodeKind::Draft,
        "the fixture wrote the row the id names"
    );
    let never = rig
        .witness
        .id_for(WorkNodeKind::Draft, "neverusedkey")
        .expect("id");
    assert_eq!(
        approved_by_reply(&orch, &draft).await,
        approved_by_reply(&orch, &never).await
    );
    let question = asked_in_public(&rig, "refs-draft", "Which?").await.id;
    assert_eq!(
        work_ref_replies(&orch, &draft, &question).await,
        work_ref_replies(&orch, &never, &question).await
    );
}

/// What each write taking `work_refs` says of `id`.
async fn work_ref_replies(
    orch: &HyllaServer,
    id: &NodeId,
    question: &NodeId,
) -> [(&'static str, String); 3] {
    let named = vec![id.to_string()];
    let created = orch
        .run_card_create(CardCreateParams {
            author: ASKER.into(),
            column: "ready".into(),
            title: "Refers".into(),
            body: "text".into(),
            work_refs: named.clone(),
            ..Default::default()
        })
        .await;
    let asked = orch
        .run_question_ask(QuestionAskParams {
            card_id: KEY.into(),
            author: ASKER.into(),
            title: "Refers?".into(),
            body: "text".into(),
            work_refs: named.clone(),
            ..Default::default()
        })
        .await;
    let followed = orch
        .run_question_answer(QuestionAnswerParams {
            question_id: question.to_string(),
            author: ASKER.into(),
            body: "text".into(),
            follow_up: Some(FollowUpParams {
                title: "Refers too?".into(),
                refs: Vec::new(),
                work_refs: named,
            }),
            links: Vec::new(),
        })
        .await;
    [
        ("hylla_card_create", less_named(&said(created), id)),
        ("hylla_question_ask", less_named(&said(asked), id)),
        (
            "hylla_question_answer follow-up",
            less_named(&said(followed), id),
        ),
    ]
}

/// A work ref checks only that its row exists, so a guess at a private id is
/// answered differently from a guess at nothing, and the edge lands on a row the
/// caller cannot see.
#[tokio::test]
async fn write_route_work_refs_answer_alike_for_a_private_and_a_never_used_id() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("hiddenref", "Hidden", "drafts", "text", &[KEPT])
        .await;
    let line = person
        .comment("hiddenref", "hiddenrefnote", "A private note.", &[KEPT])
        .await;
    let question = asked_in_public(&rig, "refs-open", "Which?").await.id;
    for (private, never) in [
        (
            person.card("hiddenref").await.id,
            rig.witness
                .id_for(WorkNodeKind::Card, "neverusedref")
                .expect("id"),
        ),
        (
            line,
            rig.witness
                .id_for(WorkNodeKind::Comment, "neverusedref")
                .expect("id"),
        ),
    ] {
        let hidden = work_ref_replies(&orch, &private, &question).await;
        let missing = work_ref_replies(&orch, &never, &question).await;
        assert_eq!(hidden, missing, "{private} against {never}");
    }

    // Where a private id sits in a list changes nothing the caller reads either.
    let asking = |refs: &[&NodeId]| QuestionAskParams {
        card_id: KEY.into(),
        author: ASKER.into(),
        title: "Refers?".into(),
        body: "text".into(),
        work_refs: refs.iter().map(ToString::to_string).collect(),
        ..Default::default()
    };
    let private = person.card("hiddenref").await.id;
    let first = rig
        .witness
        .id_for(WorkNodeKind::Card, "neverusedfirst")
        .expect("id");
    let second = rig
        .witness
        .id_for(WorkNodeKind::Card, "neverusedsecond")
        .expect("id");
    assert_eq!(
        less_named(
            &said(orch.run_question_ask(asking(&[&private, &second])).await),
            &private
        ),
        less_named(
            &said(orch.run_question_ask(asking(&[&first, &second])).await),
            &first
        ),
    );
    assert_eq!(
        said(orch.run_question_ask(asking(&[&second, &private])).await),
        said(orch.run_question_ask(asking(&[&second, &first])).await),
    );
}

/// The route still answers: a card anyone can read is a good ref whose edge lands,
/// and a missing one is refused by name.
#[tokio::test]
async fn write_route_control_work_refs_take_a_public_id_and_refuse_a_missing_one() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    person
        .made("refsseen", "Seen", "ready", "text", &[KEPT])
        .await;
    let public = person.card("refsseen").await.id;
    let question = asked_in_public(&rig, "refs-control", "Which?").await.id;
    for (route, reply) in work_ref_replies(&orch, &public, &question).await {
        let written: serde_json::Value = serde_json::from_str(&reply)
            .unwrap_or_else(|_| panic!("{route} must land, and said: {reply}"));
        let made = crate::tools::search::parse_node_id(
            written["node_id"].as_str().expect("the write's node id"),
        );
        let edges = rig.witness.edges_from(&made).await.expect("edges");
        assert!(
            edges
                .iter()
                .any(|edge| edge.kind == WorkEdgeKind::RefersTo && edge.to == public),
            "{route} left no edge to the card: {reply}"
        );
    }
    let never = rig
        .witness
        .id_for(WorkNodeKind::Card, "neverusedcontrol")
        .expect("id");
    for (route, reply) in work_ref_replies(&orch, &never, &question).await {
        assert!(reply.contains("ref-not-found"), "{route}: {reply}");
    }
}

/// Limit: a chosen key that is taken cannot act as if it were free, so the caller
/// learns the key is in use. The words are the same whoever's card holds it and
/// wherever it sits. An agent wanting no such signal lets the key be minted.
#[tokio::test]
async fn write_route_limit_create_with_a_taken_key_says_not_whose_or_where() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("takenhidden", "Takentitle", "drafts", "text", &[KEPT])
        .await;
    person
        .made("takenopen", "Takentitle", "ready", "text", &[KEPT])
        .await;
    let creating = |key: &str| CardCreateParams {
        card_id: Some(key.to_owned()),
        author: ASKER.into(),
        column: "ready".into(),
        title: "Mine".into(),
        body: "text".into(),
        ..Default::default()
    };
    let hidden = wire_refusal(
        orch.run_card_create(creating("takenhidden"))
            .await
            .expect_err("taken"),
    );
    let open = wire_refusal(
        orch.run_card_create(creating("takenopen"))
            .await
            .expect_err("taken"),
    );
    assert_eq!(
        hidden.replace("takenhidden", "<key>"),
        open.replace("takenopen", "<key>")
    );
    for word in ["drafts", "Drafts", "Takentitle", hylla_work::DEVELOPER] {
        assert!(!hidden.contains(word), "{word} in {hidden}");
    }
    orch.run_card_create(CardCreateParams {
        card_id: None,
        ..creating("minted")
    })
    .await
    .expect("a minted key says nothing");
}

/// A start of a key means only what the reader may see: a private key matches
/// nothing, crowds nothing, and is listed nowhere.
#[tokio::test]
async fn write_route_prefix_resolves_only_over_what_the_reader_sees() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    for (key, column) in [
        ("solo-hidden", "drafts"),
        ("mix-hidden", "drafts"),
        ("mix-open", "ready"),
        ("pair-hidden", "drafts"),
        ("pair-one", "ready"),
        ("pair-two", "ready"),
    ] {
        person.made(key, key, column, "text", &[KEPT]).await;
    }
    let getting = |named: &str| CardGetParams {
        card_id: named.to_owned(),
        ..Default::default()
    };
    let children = |named: &str| CardChildrenParams {
        card_key: named.to_owned(),
        limit: None,
        cursor: None,
    };

    assert_eq!(
        said(orch.run_card_get(getting("solo")).await).replace("solo", "<named>"),
        said(orch.run_card_get(getting("absent")).await).replace("absent", "<named>"),
    );
    assert_eq!(
        said(orch.run_card_children(children("solo")).await).replace("solo", "<named>"),
        said(orch.run_card_children(children("absent")).await).replace("absent", "<named>"),
    );
    assert_eq!(
        orch.run_card_get(getting("mix"))
            .await
            .expect("the one it may see")
            .card_id,
        "mix-open"
    );
    let mix = said(orch.run_card_children(children("mix")).await);
    assert!(!mix.contains("mix-hidden"), "{mix}");
    let pair = said(orch.run_card_get(getting("pair")).await);
    assert!(pair.contains("card-key-ambiguous"), "{pair}");
    assert!(
        pair.contains("pair-one") && pair.contains("pair-two"),
        "{pair}"
    );
    assert!(!pair.contains("pair-hidden"), "{pair}");
}

const WALK_CARD: &str = "walk-card";
const WALK_HIDDEN: &str = "walk-hidden";
const WALK_HELD: &str = "walk-held";
const WALK_PUBLIC: &str = "walk-public";
const WALK_COLUMN: &str = "walkprivate";
const WALK_TITLE: &str = "walktitleibis";
const WALK_BODY: &str = "walkbodyibis";
const WALK_NOTE: &str = "walknoteibis";
const WALK_ASKED: &str = "walkaskedibis";
const WALK_ANSWER: &str = "walkansweribis";
const WALK_HIDDEN_TITLE: &str = "walkhiddentitleibis";
const WALK_HELD_TITLE: &str = "walkheldtitleibis";

/// Drives every listed board route at a private fixture, both ways it can be
/// reached: naming a private row, and through a public row that a private one
/// refers to. A reply or refusal holding any mark fails, whatever the route's
/// output type says. The walk stops for nothing, so one failure names every route.
///
/// Reached: every tool in `LINE_ROUTES` and `NO_LINE_ROUTES`, plus channel delivery,
/// past MCP dispatch. Not reached: dispatch and the lagom gate, keyword search being
/// the only search leg, and a key or id the caller named itself, which an echo may
/// repeat.
#[tokio::test]
async fn write_route_every_listed_route_refuses_without_a_private_mark() {
    let rig = Rig::new().await;
    assert_drafts_private(&rig).await;
    declare_column(&rig, WALK_COLUMN, true).await;
    let person = Person::of(&rig);
    person
        .made(WALK_CARD, WALK_TITLE, "drafts", WALK_BODY, &[KEPT])
        .await;
    let note = person
        .comment(WALK_CARD, "walk-note", WALK_NOTE, &[KEPT])
        .await;
    let card = person.card(WALK_CARD).await;
    let answered = asked_on_card(&rig, &card.id, "walk-answered", WALK_ASKED).await;
    let open = asked_on_card(&rig, &card.id, "walk-open", WALK_ASKED).await;
    let answer = rig
        .witness
        .answer(&answered, Person::me(), format!("no {WALK_ANSWER}"))
        .await
        .expect("the person's answer")
        .id;
    let public = linked_from(&rig, WALK_PUBLIC, WALK_HIDDEN, "drafts").await;
    person
        .board
        .edit(
            &person.card(WALK_HIDDEN).await,
            &Person::me(),
            Some(WALK_HIDDEN_TITLE.into()),
            None,
            &person.limits,
        )
        .await
        .expect("the hidden card's title");
    person
        .made(WALK_HELD, WALK_HELD_TITLE, WALK_COLUMN, "text", &[KEPT])
        .await;
    person.put_under(WALK_HELD, &public).await;

    let hidden = person.card(WALK_HIDDEN).await.id;
    let held = person.card(WALK_HELD).await.id;
    let marks: Vec<String> = [
        WALK_TITLE,
        WALK_BODY,
        WALK_NOTE,
        WALK_ASKED,
        WALK_ANSWER,
        WALK_HIDDEN,
        WALK_HIDDEN_TITLE,
        WALK_HELD,
        WALK_HELD_TITLE,
        hidden.as_str(),
        held.as_str(),
    ]
    .iter()
    .map(|mark| (*mark).to_owned())
    .collect();
    let holds_a_mark = |text: &str| {
        marks
            .iter()
            .find(|mark| text.contains(mark.as_str()))
            .cloned()
    };
    assert_eq!(
        holds_a_mark(&format!("{:?}", person.card(WALK_CARD).await.title)).as_deref(),
        Some(WALK_TITLE),
        "the guard sees a mark in text"
    );
    assert_eq!(holds_a_mark("nothing here"), None);

    let orch = rig.rival().await;
    let pinned = rig.rival().await.with_card_pin(
        CardPin::from_optional_parts(Some(WALK_CARD.into()), Some(AGENT.into()))
            .expect("pin")
            .expect("bound"),
    );
    let channel = || {
        crate::board_channel::BoardChannel::new(
            Duration::from_millis(1),
            Author::new(KEPT).expect("reader"),
            None,
        )
    };
    let reader = rig.rival().await.with_board_channel(channel());
    let mut replies: Vec<(&'static str, String)> = Vec::new();
    let author = || ASKER.to_owned();
    let private_key = || WALK_CARD.to_owned();

    // Poll each phase separately: at opt-level 0 the inline awaits otherwise
    // reserve their temporary stack space for the entire test.
    let mut read_routes = async || {
        // The reads.
        for entry in [&note, &answered.id, &answer] {
            let got = orch
                .run_board_entry_get(BoardEntryGetParams {
                    entry_id: entry.to_string(),
                })
                .await;
            replies.push(("hylla_board_entry_get", said(got)));
        }
        replies.push((
            "hylla_board_get",
            said(
                orch.run_board_get(BoardGetParams {
                    include_threads: Some(true),
                    ..Default::default()
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_board_get",
            said(
                orch.run_board_get(BoardGetParams {
                    card_ids: Some(vec![private_key()]),
                    include_threads: Some(true),
                    ..Default::default()
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_board_get",
            said(
                orch.run_board_get(BoardGetParams {
                    columns: Some(vec!["drafts".to_owned(), WALK_COLUMN.to_owned()]),
                    include_archived: true,
                    include_threads: Some(true),
                    ..Default::default()
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_board_pending",
            said(
                reader
                    .run_board_pending(BoardPendingParams::default())
                    .await,
            ),
        ));
        for word in [
            WALK_TITLE,
            WALK_BODY,
            WALK_NOTE,
            WALK_ANSWER,
            WALK_HELD_TITLE,
        ] {
            let found = orch
                .run_board_search(crate::tools::board_search::BoardSearchParams {
                    query: Some(word.into()),
                    ..Default::default()
                })
                .await;
            // A reply may repeat the word asked for, which says nothing of the board.
            replies.push(("hylla_board_search", said(found).replace(word, "<asked>")));
        }
        for named in [WALK_CARD, "walk-"] {
            let got = orch
                .run_card_get(CardGetParams {
                    card_id: named.to_owned(),
                    include_threads: Some(true),
                    ..Default::default()
                })
                .await;
            replies.push(("hylla_card_get", said(got)));
            let children = orch
                .run_card_children(CardChildrenParams {
                    card_key: named.to_owned(),
                    limit: None,
                    cursor: None,
                })
                .await;
            replies.push(("hylla_card_children", said(children)));
        }
        let children = orch
            .run_card_children(CardChildrenParams {
                card_key: WALK_PUBLIC.to_owned(),
                limit: None,
                cursor: None,
            })
            .await;
        replies.push(("hylla_card_children", said(children)));
        replies.push((
            "hylla_card_get",
            said(
                pinned
                    .run_card_get(CardGetParams {
                        card_id: private_key(),
                        include_threads: Some(true),
                        ..Default::default()
                    })
                    .await,
            ),
        ));
        let history = orch
            .run_card_history(CardHistoryParams {
                card_key: private_key(),
            })
            .await;
        replies.push(("hylla_card_history", said(history)));
        replies.push(("hylla_board_columns", said(orch.run_board_columns().await)));
        for card_key in [Some(private_key()), None] {
            let failed = orch
                .run_board_embed_failed(BoardEmbedFailedParams {
                    card_key,
                    limit: None,
                })
                .await;
            replies.push(("hylla_board_embed_failed", said(failed)));
        }
        let retried = orch
            .run_board_embed_retry(BoardEmbedRetryParams {
                card_key: Some(private_key()),
                all: None,
            })
            .await;
        replies.push(("hylla_board_embed_retry", said(retried)));
    };
    read_routes().await;

    // The column change, both ways a refusal can quote a private row.
    let change = |yes: &NodeId| BoardColumnChangeParams {
        change: ColumnChangeWire::Rename {
            name: "backlog".into(),
            label: Some("Later".into()),
        },
        approved_by: yes.to_string(),
        author: ASKER.into(),
    };
    replies.push((
        "hylla_board_column_change",
        said(orch.run_board_column_change(change(&answer)).await),
    ));
    let yes = yes_to_removing(&rig, WALK_COLUMN).await;
    replies.push((
        "hylla_board_column_change",
        said(removing(&orch, WALK_COLUMN, &yes).await),
    ));

    // The acknowledgements, of an item on a card the reader cannot see.
    let ack = || CardAckParams {
        card_key: private_key(),
        item_id: note.to_string(),
    };
    replies.push(("hylla_card_ack", said(reader.run_card_ack(ack()).await)));
    replies.push((
        "hylla_card_ack_batch",
        said(
            reader
                .run_card_ack_batch(CardAckBatchParams { items: vec![ack()] })
                .await,
        ),
    ));

    let mut create_and_note_routes = async || {
        // The single writes, each naming the private card.
        let archive = || CardArchiveParams {
            card_key: private_key(),
            author: author(),
            archive_reach: None,
        };
        replies.push((
            "hylla_card_archive",
            said(
                orch.run_card_archive("hylla_card_archive", true, archive())
                    .await,
            ),
        ));
        replies.push((
            "hylla_card_unarchive",
            said(
                orch.run_card_archive("hylla_card_unarchive", false, archive())
                    .await,
            ),
        ));
        replies.push((
            "hylla_card_attach",
            said(
                orch.run_card_attach(CardAttachParams {
                    card_key: private_key(),
                    target_id: None,
                    author: author(),
                    paths: vec!["/nonexistent/walk.md".to_owned()],
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_card_comment",
            said(
                orch.run_card_comment(CardCommentParams {
                    card_key: Some(private_key()),
                    author: Some(author()),
                    body: "walking".into(),
                    ..Default::default()
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_card_comment",
            said(
                orch.run_card_comment(CardCommentParams {
                    card_key: Some(WALK_PUBLIC.to_owned()),
                    author: Some(author()),
                    body: "see [it](./ref/k)".into(),
                    links: vec![LinkWire {
                        key: "k".into(),
                        target: LinkTargetWire::Comment {
                            node_id: note.to_string(),
                        },
                    }],
                    ..Default::default()
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_card_outcome",
            said(
                orch.run_card_note(
                    "hylla_card_outcome",
                    WorkNodeKind::Outcome,
                    CardNoteParams {
                        card_key: Some(private_key()),
                        author: Some(author()),
                        body: "walking".into(),
                        ..Default::default()
                    },
                )
                .await,
            ),
        ));
        replies.push((
            "hylla_card_ask",
            said(
                pinned
                    .run_card_ask(CardWriteParams {
                        card_id: private_key(),
                        agent_id: AGENT.into(),
                        body: "walking".into(),
                        links: Vec::new(),
                    })
                    .await,
            ),
        ));
        replies.push((
            "hylla_card_batch",
            said(
                pinned
                    .run_card_batch(CardBatchParams {
                        card_id: private_key(),
                        agent_id: AGENT.into(),
                        items: vec![CardBatchItem::Comment {
                            body: "walking".into(),
                            links: Vec::new(),
                        }],
                    })
                    .await,
            ),
        ));
        for creating in [
            CardCreateParams {
                card_id: Some(private_key()),
                author: author(),
                column: "ready".into(),
                title: "Mine".into(),
                body: "text".into(),
                ..Default::default()
            },
            CardCreateParams {
                parent_card_id: Some(private_key()),
                author: author(),
                column: "ready".into(),
                title: "Mine".into(),
                body: "text".into(),
                ..Default::default()
            },
        ] {
            replies.push((
                "hylla_card_create",
                said(orch.run_card_create(creating).await),
            ));
        }
    };
    create_and_note_routes().await;
    let mut edit_and_question_routes = async || {
        let version = card.uuid.to_string();
        replies.push((
            "hylla_card_delete",
            said(
                orch.run_card_delete(CardDeleteParams {
                    card_key: private_key(),
                    version: version.clone(),
                    thread: Vec::new(),
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_card_delete",
            said(
                orch.run_card_delete(delete_params(&orch, WALK_PUBLIC).await)
                    .await,
            ),
        ));
        replies.push((
            "hylla_board_purge_archived",
            said(
                orch.run_archive_purge(ArchivePurgeParams {
                    keep_authors: vec![author()],
                    keep_commenters: Vec::new(),
                    keep_keys: vec![WALK_PUBLIC.to_owned()],
                    dry_run: true,
                    expected_selection: None,
                    project: "/nonexistent".to_owned(),
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_card_edit",
            said(
                orch.run_card_edit(CardEditParams {
                    card_key: private_key(),
                    author: author(),
                    version: Some(version.clone()),
                    title: Some("Read it".into()),
                    body: None,
                    links: None,
                    to: None,
                    editors: None,
                    make_project_owned: false,
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_card_outline",
            said(
                orch.run_card_outline(CardOutlineParams {
                    card_key: private_key(),
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_card_patch",
            said(
                orch.run_card_patch(CardPatchParams {
                    card_key: private_key(),
                    author: author(),
                    version,
                    title: Some("Read it".into()),
                    ops: Vec::new(),
                    links_add: Vec::new(),
                    links_remove: Vec::new(),
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_card_move",
            said(
                orch.run_card_move(CardMoveParams {
                    card_key: private_key(),
                    author: author(),
                    column: "ready".into(),
                    position: None,
                    ask: None,
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_card_pin",
            said(
                orch.run_card_pin(CardPinParams {
                    card_key: private_key(),
                    author: author(),
                    pinned: true,
                })
                .await,
            ),
        ));
        for (card_key, parent_card_key) in [(WALK_CARD, ""), (WALK_PUBLIC, WALK_CARD)] {
            let moved = orch
                .run_card_reparent(CardReparentParams {
                    card_key: card_key.to_owned(),
                    author: author(),
                    parent_card_key: parent_card_key.to_owned(),
                    version: None,
                })
                .await;
            replies.push(("hylla_card_reparent", said(moved)));
        }
        replies.push((
            "hylla_card_style",
            said(
                orch.run_card_style(CardStyleParams {
                    card_key: private_key(),
                    author: author(),
                    kind: None,
                    colour: None,
                })
                .await,
            ),
        ));
        replies.push((
            "hylla_question_ask",
            said(
                orch.run_question_ask(QuestionAskParams {
                    card_id: private_key(),
                    author: author(),
                    title: "Walking?".into(),
                    body: "text".into(),
                    ..Default::default()
                })
                .await,
            ),
        ));
        for question in [&answered.id, &open.id] {
            let replied = orch
                .run_question_answer(QuestionAnswerParams {
                    question_id: question.to_string(),
                    author: author(),
                    body: "walking".into(),
                    follow_up: None,
                    links: Vec::new(),
                })
                .await;
            replies.push(("hylla_question_answer", said(replied)));
        }
    };
    edit_and_question_routes().await;

    // The batches, one item at a time so that each item's refusal is read.
    for item in [
        BoardBatchItem::Create {
            card_key: Some(private_key()),
            column: "ready".into(),
            title: "Mine".into(),
            body: "text".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            parent_card_key: None,
            to: Vec::new(),
            links: Vec::new(),
            ask: None,
        },
        BoardBatchItem::Move {
            card_key: private_key(),
            column: "ready".into(),
            position: None,
            ask: None,
        },
        BoardBatchItem::Archive {
            card_key: private_key(),
        },
        BoardBatchItem::Unarchive {
            card_key: private_key(),
        },
        BoardBatchItem::Ask {
            card_key: private_key(),
            title: "Walking?".into(),
            body: "text".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
            to: Vec::new(),
            links: Vec::new(),
        },
        BoardBatchItem::Comment {
            card_key: private_key(),
            body: "walking".into(),
            escalate: false,
            label: None,
            notify: None,
            to: Vec::new(),
            links: Vec::new(),
        },
        BoardBatchItem::Outcome {
            card_key: private_key(),
            body: "walking".into(),
            label: None,
            links: Vec::new(),
        },
        BoardBatchItem::Attach {
            card_key: private_key(),
            target_id: None,
            paths: vec!["/nonexistent/walk.md".to_owned()],
        },
    ] {
        let batched = orch
            .run_board_batch(BoardBatchParams {
                author: author(),
                items: vec![item],
            })
            .await;
        replies.push(("hylla_board_batch", said(batched)));
    }
    // A name names no card, so the walk reaches the route with one that is on no board.
    replies.push((
        "hylla_board_name_remove",
        said(
            orch.run_board_name_remove(crate::tools::board_name::BoardNameRemoveParams {
                name: "nobody".to_owned(),
            })
            .await,
        ),
    ));

    let reached: BTreeSet<&str> = replies.iter().map(|(route, _)| *route).collect();
    let listed: BTreeSet<&str> = LINE_ROUTES.into_iter().chain(NO_LINE_ROUTES).collect();
    assert_eq!(reached, listed, "every listed route is walked");

    let mut watcher = crate::board_channel::Watcher::start(
        channel(),
        Arc::new(
            WorkGraph::open_at(&rig.db_path, &rig.cascade)
                .await
                .expect("the channel's connection"),
        ),
        Some(
            SettingsDb::open(&rig.settings_path)
                .await
                .expect("the channel's settings"),
        ),
    );
    let events = watcher.poll().await.expect("poll");
    replies.push(("channel delivery", format!("{events:?}")));

    let leaks: Vec<String> = replies
        .iter()
        .filter_map(|(route, text)| {
            holds_a_mark(text).map(|mark| format!("{route} held {mark}: {text}"))
        })
        .collect();
    assert!(leaks.is_empty(), "{}", leaks.join("\n"));
}

/// A step card with a comment to the reader, and the column its body holds.
async fn step_card_with_a_note(rig: &Rig, run_key: &str, column: &str) -> NodeId {
    let orch = || Author::new(ASKER).expect("author");
    let run = rig
        .witness
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Run,
                key: run_key.into(),
                author: orch(),
                body: "wf".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    let card = rig
        .witness
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Card,
                key: format!("{run_key}:step%3A0"),
                author: orch(),
                body: column.into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::StepOf, run.id)],
        )
        .await
        .expect("step card");
    rig.witness
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("{column}-step-note"),
                author: orch(),
                body: "A step note.".into(),
                to: vec![KEPT.to_owned()],
            },
            &[(WorkEdgeKind::On, card.id)],
        )
        .await
        .expect("comment")
        .id
}

/// Whether `item` reaches the reader by each of the two routes that deliver.
async fn delivered_to_the_reader(rig: &Rig, item: &NodeId) -> (bool, bool) {
    let channel = || {
        crate::board_channel::BoardChannel::new(
            Duration::from_millis(1),
            Author::new(KEPT).expect("reader"),
            None,
        )
    };
    let pending = rig
        .rival()
        .await
        .with_board_channel(channel())
        .run_board_pending(BoardPendingParams::default())
        .await
        .expect("pending");
    let mut watcher = crate::board_channel::Watcher::start(
        channel(),
        Arc::new(
            WorkGraph::open_at(&rig.db_path, &rig.cascade)
                .await
                .expect("the channel's connection"),
        ),
        Some(
            SettingsDb::open(&rig.settings_path)
                .await
                .expect("the channel's settings"),
        ),
    );
    let events = watcher.poll().await.expect("poll");
    (
        pending.items.iter().any(|i| i.item_id == item.as_str()),
        events.iter().any(|e| e.meta["item_id"] == item.as_str()),
    )
}

/// A run's card keeps its column in its body, and a declared event may name a
/// private column, since only the column's being declared is checked. The board's
/// reads count that as the card's column, so delivery has to as well.
#[tokio::test]
async fn write_route_run_card_in_a_private_column_is_not_delivered() {
    let rig = Rig::new().await;
    assert_drafts_private(&rig).await;
    let note = step_card_with_a_note(&rig, "step-run-hidden", "drafts").await;
    assert_eq!(delivered_to_the_reader(&rig, &note).await, (false, false));
}

/// The same step in a column agents can see is delivered by both routes, so the
/// test above cannot pass by the fixture delivering nothing.
#[tokio::test]
async fn write_route_control_run_card_in_a_public_column_is_delivered() {
    let rig = Rig::new().await;
    let note = step_card_with_a_note(&rig, "step-run-open", "backlog").await;
    assert_eq!(delivered_to_the_reader(&rig, &note).await, (true, true));
}

/// Every file a card held stays attached after a swap, so going back to the first one
/// finds it on the card and reaches the compare of what is linked. One link before and
/// one after, so a fix that counts them says the wrong words here.
#[tokio::test]
async fn private_era_swapping_back_to_a_file_the_card_still_holds_says_files_changed() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("swapback", "Swap back", "drafts", "text", &[KEPT])
        .await;
    let (_first_project, _first, first) = person.file_link(&rig).await;
    let (_second_project, _second, second) = person
        .named_file_link(&rig, "swappedinquokka.md", b"another file\n")
        .await;
    person.link_all(&rig, "swapback", vec![first.clone()]).await;
    person.link_all(&rig, "swapback", vec![second]).await;
    let id = person.card("swapback").await.id;
    assert_eq!(
        rig.witness.attachments_of(&id).await.expect("files").len(),
        2,
        "both files are on the card, or this write attaches one"
    );
    let before = lines_of(&rig, "swapback", links_edit).await;
    person.link_all(&rig, "swapback", vec![first]).await;
    let line = new_links_line(&rig, "swapback", &before).await;
    person.move_to("swapback", "ready").await;
    assert_eq!(
        line_read(&server, "swapback", &line).await.0,
        CHANGED_FILES,
        "going back to a file the card holds changes a file"
    );
}

/// A name added back is no longer off, though the line that took it off stays in the
/// thread. The decision ahead reads the compact removals, so a card that never added
/// it back shows the removal still counts.
#[tokio::test]
async fn private_era_default_added_back_goes_on_an_unpicked_settings_decision() {
    let rig = Rig::new().await;
    declare_the_defaults(&rig).await;
    let person = Person::of(&rig);
    sent_with_a_default_taken_off(&rig, "backon", "ready").await;
    person.send_to("backon", &[KEPT, TAKEN_OFF]).await;
    sent_with_a_default_taken_off(&rig, "stilloff", "ready").await;
    let mut read = Vec::new();
    for key in ["backon", "stilloff"] {
        let question = asked_on(&rig, key).await;
        recorded_denial(&rig, &question.id).await;
        let head = rig.witness.head().await.expect("head");
        let ahead = hylla_work::settings_request::DecisionsAhead::read(
            &rig.witness,
            &head,
            &rig.witness_settings,
        )
        .await
        .expect("ahead");
        read.push(ahead.on_question(&question.id).expect("decided").to.clone());
    }
    assert_eq!(
        read[0],
        [ASKER, STILL_ON, TAKEN_OFF],
        "added back, the default hears the decision"
    );
    assert_eq!(read[1], [ASKER, STILL_ON], "never added back, it does not");
}

/// `settings.db` holds this decision on `question`, and the board has not yet written it.
async fn recorded_denial(rig: &Rig, question: &NodeId) {
    hylla_work::settings_request::record(
        &rig.witness,
        &rig.witness_settings,
        question,
        &Person::me(),
        hylla_settings::SettingsDecision::Deny { comment: None },
        None,
    )
    .await
    .expect("recorded with no pick");
}

/// The column a decision sends a card to, which a fixture relies on being open or not.
async fn decided(rig: &Rig) -> (String, bool) {
    let done = hylla_work::settings_request::decided_column(&rig.witness_settings)
        .await
        .expect("the decided column");
    let private = hylla_work::board_columns(&rig.witness_settings)
        .await
        .expect("columns")
        .is_private(&done);
    (done, private)
}

/// No write of the person's can make this row, and a store can hold one. It names no
/// question, so it approves nothing, and it reads as what it is: an id that never was
/// would send the agent looking for the wrong thing.
#[tokio::test]
async fn write_route_approved_by_an_answer_on_no_question_says_it_answers_none() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let orphan = rig
        .witness
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Answer,
                key: "orphanyes".into(),
                author: Person::me(),
                body: "yes".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("an answer with no edge")
        .id;
    let reply = approved_by_reply(&orch, &orphan).await;
    assert!(
        reply.contains("the answer <named> answers no question"),
        "an answer with no question to name: {reply}"
    );
}

/// A question on no card is damage, so the claim fails loud where the person's route
/// can read why. An agent reads only that a check failed, never the row's id or reason.
#[tokio::test]
async fn write_route_approved_by_a_question_on_no_card_fails_loud_and_tells_an_agent_nothing() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let question = rig
        .witness
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "orphanask".into(),
                author: Author::new(ASKER).expect("author"),
                body: "May I remove the column secret?".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("a question with no edge");
    let yes = rig
        .witness
        .answer(&question, Person::me(), "yes")
        .await
        .expect("the person's yes")
        .id;
    let failed = Person::of(&rig)
        .board
        .change_column_approved(
            &hylla_work::ColumnChange::Remove {
                name: "secret".into(),
            },
            &yes,
            &Author::new(ASKER).expect("author"),
        )
        .await
        .expect_err("a yes on no card approves nothing");
    let BoardControlError::Work(source) = &failed else {
        panic!("{failed:?}");
    };
    let WorkError::Corrupt { id, reason } = &**source else {
        panic!("{source:?}");
    };
    assert_eq!(id, &question.id);
    assert_eq!(
        reason, "a question hangs on no card",
        "the person's route keeps the reason"
    );

    let wire = said(removing(&orch, "secret", &yes).await);
    assert!(wire.contains("read-cannot-complete"), "{wire}");
    assert!(!wire.contains(question.id.as_str()), "{wire}");
    assert!(!wire.contains(reason.as_str()), "{wire}");
}

/// Every board read shows a recorded decision ahead of its write, so a card the
/// decision takes out of the person's column is seen by that rule, on a write route too.
#[tokio::test]
async fn write_route_approved_by_sees_a_private_row_once_a_recorded_decision_takes_it_out() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("aheadout", "Ahead", "backlog", "text", &[KEPT])
        .await;
    let question = asked_on(&rig, "aheadout").await;
    let note = person
        .comment("aheadout", "aheadoutnote", "A note.", &[KEPT])
        .await;
    person.move_to("aheadout", "drafts").await;
    let (_, done_private) = decided(&rig).await;
    assert!(!done_private, "the fixture needs an open decided column");
    let never = rig
        .witness
        .id_for(WorkNodeKind::Answer, "neverusedapproval")
        .expect("id");
    let missing = approved_by_reply(&orch, &never).await;
    assert_eq!(
        approved_by_reply(&orch, &note).await,
        missing,
        "the note reads as missing before the decision"
    );
    recorded_denial(&rig, &question.id).await;
    assert_ne!(
        approved_by_reply(&orch, &note).await,
        missing,
        "the recorded decision takes the card out of private"
    );
}

/// The same rule the other way: a decision sending a card to a private column hides its
/// rows from the moment it is recorded, though the card's stored column is still open.
#[tokio::test]
async fn write_route_approved_by_hides_a_row_once_a_recorded_decision_takes_it_private() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    person
        .made("aheadin", "Ahead", "backlog", "text", &[KEPT])
        .await;
    let question = asked_on(&rig, "aheadin").await;
    let note = person
        .comment("aheadin", "aheadinnote", "A note.", &[KEPT])
        .await;
    let never = rig
        .witness
        .id_for(WorkNodeKind::Answer, "neverusedapproval")
        .expect("id");
    let missing = approved_by_reply(&orch, &never).await;
    assert_ne!(
        approved_by_reply(&orch, &note).await,
        missing,
        "the note answers as itself before the decision"
    );
    let (done, _) = decided(&rig).await;
    rig.make_private(&done, true).await;
    recorded_denial(&rig, &question.id).await;
    assert_eq!(
        approved_by_reply(&orch, &note).await,
        missing,
        "the recorded decision takes the card private"
    );
}

/// A write naming no id has no use for the decisions, so a decision the board can no longer
/// read refuses only the write that names one: a card can still be made beside it.
#[tokio::test]
async fn write_route_create_naming_no_id_reads_no_decision() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    person
        .made("noread", "Noread", "backlog", "text", &[KEPT])
        .await;
    let question = asked_on(&rig, "noread").await;
    recorded_denial(&rig, &question.id).await;
    let event = rig
        .witness_settings
        .vocab_event_get(hylla_work::settings_request::DECIDED_EVENT)
        .await
        .expect("read")
        .expect("declared");
    rig.witness_settings
        .vocab_event_declare(&event.name, &event.scope, None)
        .await
        .expect("the decided column is no longer declared");
    let creating = |work_refs: Vec<String>| CardCreateParams {
        author: ASKER.into(),
        column: "ready".into(),
        title: "Mine".into(),
        body: "text".into(),
        work_refs,
        ..Default::default()
    };
    let refused = orch
        .run_card_create(creating(vec![person.card("noread").await.id.to_string()]))
        .await
        .expect_err("naming an id reads the decisions, which cannot be read");
    assert!(
        format!("{refused:?}").contains("NoDecidedColumn"),
        "any other refusal leaves this fixture proving nothing: {refused:?}"
    );
    let made = orch
        .run_card_create(creating(Vec::new()))
        .await
        .expect("a create naming no id reads no decision");
    let made = crate::tools::search::parse_node_id(made.node_id);
    assert_eq!(
        rig.witness
            .node(&made)
            .await
            .expect("the card landed")
            .column
            .as_deref(),
        Some("ready")
    );
}

/// Limit: a row on no card is seen, as `Sight::sees_stored` says, so a run named as an
/// approval says what kind it is and a ref to it lands. Such a row is no one's card.
#[tokio::test]
async fn write_route_limit_a_run_on_no_card_says_its_kind_and_takes_a_ref() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let run = rig
        .witness
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Run,
                key: "limitrun".into(),
                author: Author::new(ASKER).expect("author"),
                body: "wf".into(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run")
        .id;
    let reply = approved_by_reply(&orch, &run).await;
    assert!(
        reply.contains("<named> is a work.run, not an answer"),
        "a run says its kind: {reply}"
    );
    let made = orch
        .run_card_create(CardCreateParams {
            author: ASKER.into(),
            column: "ready".into(),
            title: "Refers".into(),
            body: "text".into(),
            work_refs: vec![run.to_string()],
            ..Default::default()
        })
        .await;
    assert!(made.is_ok(), "{}", said(made));
}

/// A file or receipt on nothing reads as an id that never was. An agent can guess such
/// an id, so the read of its card ends in the same reply and never fails the route.
#[tokio::test]
async fn write_route_approved_by_answers_alike_for_a_never_used_file_or_receipt() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let never = rig
        .witness
        .id_for(WorkNodeKind::Answer, "neverusedapproval")
        .expect("id");
    let missing = approved_by_reply(&orch, &never).await;
    let question = asked_in_public(&rig, "refs-never-row", "Which?").await.id;
    for kind in [WorkNodeKind::Attachment, WorkNodeKind::Receipt] {
        let id = rig.witness.id_for(kind, "neverusedrow").expect("id");
        assert_eq!(approved_by_reply(&orch, &id).await, missing, "{id}");
        for (route, reply) in work_ref_replies(&orch, &id, &question).await {
            assert!(reply.contains("ref-not-found"), "{route}: {reply}");
        }
    }
}

/// What the person's own route gets back when the removal of `column` is refused, ahead
/// of the wire, where no id is read.
async fn removal_refused(rig: &Rig, column: &str) -> BoardControlError {
    let yes = yes_to_removing(rig, column).await;
    Person::of(rig)
        .board
        .change_column_approved(
            &hylla_work::ColumnChange::Remove {
                name: column.into(),
            },
            &yes,
            &Author::new(ASKER).expect("author"),
        )
        .await
        .expect_err("a column holding a card stays")
}

/// The error an agent's refusal is built from holds no id of a card in a private
/// column, so no later field added to the reply can carry one. An open column's keeps
/// them, so this cannot pass by the error losing its ids everywhere.
#[tokio::test]
async fn write_route_private_column_refusal_carries_no_card_id_in_its_error() {
    let rig = Rig::new().await;
    let person = Person::of(&rig);
    declare_column(&rig, "hushedids", true).await;
    declare_column(&rig, "openids", false).await;
    person
        .made("idshidden", "Held", "hushedids", "text", &[KEPT])
        .await;
    person
        .made("idsseen", "Seen", "openids", "text", &[KEPT])
        .await;

    let hidden = removal_refused(&rig, "hushedids").await;
    let BoardControlError::ColumnNotEmpty { cards, ids, .. } = &hidden else {
        panic!("{hidden:?}");
    };
    assert!(cards.is_empty(), "{cards:?}");
    assert!(ids.is_empty(), "the private refusal carries no id: {ids:?}");

    let open = removal_refused(&rig, "openids").await;
    let BoardControlError::ColumnNotEmpty { ids, .. } = &open else {
        panic!("{open:?}");
    };
    assert_eq!(*ids, vec![person.card("idsseen").await.id]);
}

/// The refused change takes time, and the person can turn the column private meanwhile.
/// The refusal goes by what is private when it is said, so a title stays out of it. The
/// write is held after the claim's reads, so the order is forced, not hoped for.
#[tokio::test]
async fn write_route_private_column_refusal_goes_by_the_policy_read_after_the_refused_change() {
    const COLUMN: &str = "turnedhushed";
    const TITLE: &str = "turnedtitlewren";
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    declare_column(&rig, COLUMN, false).await;
    Person::of(&rig)
        .made("turnedheld", TITLE, COLUMN, "text", &[KEPT])
        .await;
    let yes = yes_to_removing(&rig, COLUMN).await;
    rig.gate.arm();
    let (refused, ()) = tokio::join!(
        removing(&server, COLUMN, &yes),
        rig.while_held(rig.make_private(COLUMN, true))
    );
    assert_eq!(rig.gate.reaches(), 1, "the claim is the write held");
    let refusal = wire_refusal(refused.expect_err("a column holding a card stays"));
    assert!(refusal.contains("column-not-empty"), "{refusal}");
    assert!(
        !refusal.contains(TITLE),
        "a column turned private meanwhile hides its cards: {refusal}"
    );
}

/// On a column agents can see, every card to move is named, in the plural.
#[tokio::test]
async fn write_route_control_public_column_refusal_over_two_cards_names_them_all() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    declare_column(&rig, "openmany", false).await;
    let mut held = Vec::new();
    for (key, title) in [("seenone", "seentitleone"), ("seentwo", "seentitletwo")] {
        person.made(key, title, "openmany", "text", &[KEPT]).await;
        held.push((person.card(key).await.id, title));
    }
    held.sort();
    let refusal = column_refusal(&rig, &orch, "openmany").await;
    let words = format!(
        "the column openmany still holds cards: “{}”, “{}”. \
         Move or archive and delete them first; nothing was removed",
        held[0].1, held[1].1
    );
    assert!(
        refusal.contains(&words),
        "two cards read as cards: {refusal}"
    );
}

/// With nothing it may name, the refusal is these fixed words, and never an empty list
/// or a word that says nothing refers to the card.
#[tokio::test]
async fn write_route_delete_refusal_with_nothing_to_name_says_something_unseen_refers_to_it() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let linked = linked_from(&rig, "delsaid", "hiddensayer", "drafts").await;
    let refusal = delete_refusal(&orch, "delsaid").await;
    let words = format!(
        "{linked} is still pointed at by something the caller cannot see; nothing was deleted"
    );
    assert!(
        refusal.contains(&words),
        "the fixed words for what it may not name: {refusal}"
    );
}

/// A place set while a card moves between the person's columns is theirs, as the
/// columns are.
#[tokio::test]
async fn write_route_move_between_private_columns_at_a_place_holds_no_place() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    declare_column(&rig, HUSHED_COLUMN, true).await;
    let person = Person::of(&rig);
    person
        .made("placedhush", "Placed", "drafts", "text", &[KEPT])
        .await;
    person
        .made("placedbeside", "Beside it", HUSHED_COLUMN, "text", &[KEPT])
        .await;
    person
        .board
        .place_outcome(
            &person.card("placedhush").await,
            &Person::me(),
            HUSHED_COLUMN,
            Some(1),
        )
        .await
        .expect("between private columns at a place");
    person.move_to("placedhush", "ready").await;

    let lines = lines_of(&rig, "placedhush", |change| {
        matches!(
            change,
            BoardChange::Moved {
                position: Some(_),
                ..
            }
        )
    })
    .await;
    let [line] = lines.as_slice() else {
        panic!("one move at a place: {lines:?}");
    };
    let stored = rig.witness.node(line).await.expect("line");
    assert_eq!(stored.body, hylla_work::PRIVATE_MOVE_WORDS, "the fixture");
    let (_, wire) = line_read(&orch, "placedhush", line).await;
    let wire = wire.expect("a line records its change");
    assert!(
        wire.get("position").is_none(),
        "a place reached the agent: {wire}"
    );
    assert_eq!(
        wire.get("hidden"),
        Some(&serde_json::json!(["from", "to", "position"]))
    );
}

/// A batch is checked whole before any of it lands, so a later item may refer to a card
/// an earlier one makes, and its edge lands on that card.
#[tokio::test]
async fn write_route_batch_item_refers_to_a_card_an_earlier_item_makes() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let first = rig
        .witness
        .id_for(WorkNodeKind::Card, "batchfirst")
        .expect("id");
    let second = rig
        .witness
        .id_for(WorkNodeKind::Card, "batchsecond")
        .expect("id");
    let create = |key: &str, work_refs: Vec<String>| BoardBatchItem::Create {
        card_key: Some(key.into()),
        column: "ready".into(),
        title: key.into(),
        body: "text".into(),
        refs: Vec::new(),
        work_refs,
        parent_card_key: None,
        to: Vec::new(),
        links: Vec::new(),
        ask: None,
    };
    let done = orch
        .run_board_batch(BoardBatchParams {
            author: ASKER.into(),
            items: vec![
                create("batchfirst", Vec::new()),
                create("batchsecond", vec![first.to_string()]),
            ],
        })
        .await
        .unwrap_or_else(|refusal| {
            panic!(
                "a later item may refer to a card an earlier one makes: {}",
                wire_refusal(refusal)
            )
        });
    assert_eq!(done.items.len(), 2);
    let edges = rig.witness.edges_from(&second).await.expect("edges");
    assert!(
        edges
            .iter()
            .any(|edge| edge.kind == WorkEdgeKind::RefersTo && edge.to == first),
        "{edges:?}"
    );
}

/// A run's card has no column of its own, and the column its body holds counts: in the
/// person's column, no start of its key names it, and in an open one the same start does.
#[tokio::test]
async fn write_route_prefix_reads_a_run_card_by_the_column_its_body_holds() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    step_card_with_a_note(&rig, "stepcovert", "drafts").await;
    step_card_with_a_note(&rig, "stepshown", "backlog").await;
    let getting = |named: &str| CardGetParams {
        card_id: named.to_owned(),
        ..Default::default()
    };
    assert_eq!(
        said(orch.run_card_get(getting("stepcovert")).await).replace("stepcovert", "<named>"),
        said(orch.run_card_get(getting("stepabsent")).await).replace("stepabsent", "<named>"),
        "a run card in a private column is named by no start of its key"
    );
    let shown = orch
        .run_card_get(getting("stepshown"))
        .await
        .expect("a run card in an open column");
    assert!(shown.card_id.starts_with("stepshown"), "{}", shown.card_id);
}

/// A start of a key goes by the column a recorded decision leaves a card in, as the
/// whole-board read does. The stored column is still open, so without that rule the
/// private card would come back whole.
#[tokio::test]
async fn write_route_prefix_leaves_out_a_card_a_recorded_decision_takes_private() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    let person = Person::of(&rig);
    person
        .made("aheadnamed", "Ahead", "backlog", "text", &[KEPT])
        .await;
    let question = asked_on(&rig, "aheadnamed").await;
    let getting = |named: &str| CardGetParams {
        card_id: named.to_owned(),
        ..Default::default()
    };
    assert_eq!(
        orch.run_card_get(getting("aheadnam"))
            .await
            .expect("the card, before the decision")
            .card_id,
        "aheadnamed"
    );
    let (done, _) = decided(&rig).await;
    rig.make_private(&done, true).await;
    recorded_denial(&rig, &question.id).await;
    assert_eq!(
        said(orch.run_card_get(getting("aheadnam")).await).replace("aheadnam", "<named>"),
        said(orch.run_card_get(getting("absentnam")).await).replace("absentnam", "<named>"),
        "a recorded decision takes the card out of every start of a key"
    );
}

/// A sending line's stored row holds a column its reply leaves out, and a going-in line's
/// a place; a going-in line with no place hides nothing. All three are the card's
/// history, so no search reaches any of them, while a plain comment in the same words
/// keeps its score.
#[tokio::test]
async fn write_route_sending_and_going_in_lines_are_never_reached_beside_a_plain_comment() {
    let rig = Rig::new().await;
    let orch = rig.rival().await;
    assert_drafts_private(&rig).await;
    let person = Person::of(&rig);
    person
        .made("sendscored", "Sent", "drafts", "text", &[KEPT])
        .await;
    person.move_to("sendscored", "ready").await;
    let revealed =
        |change: &BoardChange| matches!(change, BoardChange::Moved { revealed: true, .. });
    let concealed = |change: &BoardChange| {
        matches!(
            change,
            BoardChange::Moved {
                concealed: true,
                ..
            }
        )
    };
    let sent = lines_of(&rig, "sendscored", revealed).await;
    let [sent] = sent.as_slice() else {
        panic!("one sending line: {sent:?}");
    };

    person
        .made("goingscored", "Going", "ready", "text", &[KEPT])
        .await;
    person
        .made("goingscoredbeside", "Beside it", "drafts", "text", &[KEPT])
        .await;
    person
        .board
        .place_outcome(
            &person.card("goingscored").await,
            &Person::me(),
            "drafts",
            Some(1),
        )
        .await
        .expect("into the person's column at a place");
    person.move_to("goingscored", "ready").await;
    let going = lines_of(&rig, "goingscored", concealed).await;
    let [going] = going.as_slice() else {
        panic!("one going-in line: {going:?}");
    };

    person
        .made("barescored", "Bare", "ready", "text", &[KEPT])
        .await;
    person.move_to("barescored", "drafts").await;
    person.move_to("barescored", "ready").await;
    let bare = lines_of(&rig, "barescored", concealed).await;
    let [bare] = bare.as_slice() else {
        panic!("one bare going-in line: {bare:?}");
    };

    person
        .made("plainsent", "Plain", "ready", "text", &[KEPT])
        .await;
    let plain = person
        .comment("plainsent", "plainsentnote", "Moved to Ready.", &[KEPT])
        .await;

    // Each line says "moved", and the plain comment saying it is found with a real
    // score; no search reaches a line, the person's or an agent's, since each is
    // the card's history, whatever its row hides.
    let reply = search(&orch, "moved").await;
    assert!(score_of(&reply, &plain) > 0.0, "{reply:?}");
    assert!(person_score(&rig, "moved", &plain).await > 0.0);
    for line in [bare, sent, going] {
        assert!(
            stored_words(&rig, line).await.contains("moved"),
            "the fixture: {line} says moved"
        );
        assert!(!reaches(&reply, line), "{line}: {reply:?}");
        assert!(!person_reaches(&rig, "moved", line).await, "{line}");
    }
}

/// A move losing a race to the person's own move into their private column is told the one
/// fixed sentence. Named limit: it learns that someone wrote to a card it was just reading,
/// and not who or what. The write is held after its reads, so the race fires every time.
#[tokio::test]
async fn write_route_a_move_losing_to_the_person_says_only_the_fixed_sentence() {
    let mut rig = Rig::new().await;
    let server = rig.server(None).await;
    declare_column(&rig, HUSHED_COLUMN, true).await;
    let person = Person::of(&rig);
    rig.gate.arm();
    let (moved, ()) = tokio::join!(
        server.run_card_move(move_to("secret")),
        rig.while_held(person.move_to(KEY, HUSHED_COLUMN))
    );
    assert_eq!(rig.gate.reaches(), 1, "the agent's move is the write held");
    assert_eq!(
        wire_refusal(moved.expect_err("a stale card must not land")),
        "`hylla_card_move` refused: another writer changed it first {\"hylla_error\":\"drift\"}"
    );
}

/// A column agents may read, for the public half of each race.
const OPEN_COLUMN: &str = "openheron";

/// A rig whose card an agent may edit, with a column of each kind to lose it to.
async fn raced_rig() -> Rig {
    let rig = Rig::with_maker(ASKER).await;
    declare_column(&rig, HUSHED_COLUMN, true).await;
    declare_column(&rig, OPEN_COLUMN, false).await;
    rig
}

/// Where the person takes the raced card: an open column, or one going private.
fn taken_to(private: bool) -> &'static str {
    if private { HUSHED_COLUMN } else { OPEN_COLUMN }
}

/// Everything the wire carries for a lost race on `tool`, compared whole. Its code stays
/// `drift`, and no field says what moved.
fn assert_fixed_drift(tool: &str, refusal: CardToolError) {
    let wire: rmcp::ErrorData = refusal.into();
    assert_eq!(
        &*wire.message,
        format!("`{tool}` refused: another writer changed it first")
    );
    assert_eq!(
        wire.data,
        Some(serde_json::json!({"hylla_error": "drift"})),
        "{tool}"
    );
    assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS, "{tool}");
}

/// That the write lost on the row its test means to race, so the test proves that row.
fn assert_lost_on(refusal: &CardToolError, kind: WorkNodeKind) {
    let CardToolError::Refused { source, .. } = refusal else {
        panic!("not a refusal: {refusal:?}");
    };
    let WorkError::Drift { id, .. } = &**source else {
        panic!("not a drift: {source:?}");
    };
    assert_eq!(WorkNodeKind::of_id(id), Some(kind), "{id}");
}

/// One agent write the person's move of the card can beat.
#[derive(Clone, Copy, Debug)]
enum RacedWrite {
    Move,
    Archive,
    Restore,
    EditText,
    EditRecipients,
    EditEditors,
    Pin,
    Style,
    Reparent,
    Delete,
}

impl RacedWrite {
    fn tool(self) -> &'static str {
        match self {
            Self::Move => "hylla_card_move",
            Self::Archive => "hylla_card_archive",
            Self::Restore => "hylla_card_unarchive",
            Self::EditText | Self::EditRecipients | Self::EditEditors => "hylla_card_edit",
            Self::Pin => "hylla_card_pin",
            Self::Style => "hylla_card_style",
            Self::Reparent => "hylla_card_reparent",
            Self::Delete => "hylla_card_delete",
        }
    }

    /// What the write needs before the race. A nesting row exists first, since the first
    /// re-parent's own making of one is a write of its own.
    async fn prepare(self, rig: &Rig) {
        let person = Person::of(rig);
        match self {
            Self::Restore => person.archive(KEY).await,
            Self::Reparent => {
                person.born_in("racedparent", "backlog", "text").await;
                person.born_in("racedsibling", "backlog", "text").await;
                let parent = person.card("racedparent").await.id;
                person.put_under("racedsibling", &parent).await;
            }
            _ => {}
        }
    }

    async fn run(self, server: &HyllaServer) -> Result<(), CardToolError> {
        let edit = CardEditParams {
            card_key: KEY.into(),
            author: ASKER.into(),
            version: None,
            title: None,
            body: None,
            links: None,
            to: None,
            editors: None,
            make_project_owned: false,
        };
        let archive = CardArchiveParams {
            card_key: KEY.into(),
            author: ASKER.into(),
            archive_reach: None,
        };
        match self {
            Self::Move => server.run_card_move(move_to("secret")).await.map(drop),
            Self::Archive => server
                .run_card_archive(self.tool(), true, archive)
                .await
                .map(drop),
            Self::Restore => server
                .run_card_archive(self.tool(), false, archive)
                .await
                .map(drop),
            Self::EditText => server
                .run_card_edit(CardEditParams {
                    title: Some("Edited by the agent".into()),
                    ..edit
                })
                .await
                .map(drop),
            Self::EditRecipients => server
                .run_card_edit(CardEditParams {
                    to: Some(Vec::new()),
                    ..edit
                })
                .await
                .map(drop),
            Self::EditEditors => server
                .run_card_edit(CardEditParams {
                    editors: Some(vec!["watcher".to_owned()]),
                    ..edit
                })
                .await
                .map(drop),
            Self::Pin => server
                .run_card_pin(CardPinParams {
                    card_key: KEY.into(),
                    author: ASKER.into(),
                    pinned: true,
                })
                .await
                .map(drop),
            Self::Style => server
                .run_card_style(CardStyleParams {
                    card_key: KEY.into(),
                    author: ASKER.into(),
                    kind: None,
                    colour: Some("red".into()),
                })
                .await
                .map(drop),
            Self::Reparent => server
                .run_card_reparent(CardReparentParams {
                    card_key: KEY.into(),
                    author: ASKER.into(),
                    parent_card_key: "racedparent".into(),
                    version: None,
                })
                .await
                .map(drop),
            Self::Delete => server
                .run_card_delete(delete_params(server, KEY).await)
                .await
                .map(drop),
        }
    }
}

/// Runs `write` losing to the person's move of the card, into an open column and into one
/// going private, and holds the whole reply to the one fixed form both times.
async fn assert_loses_in_fixed_words(write: RacedWrite) {
    for private in [false, true] {
        let mut rig = raced_rig().await;
        write.prepare(&rig).await;
        let server = rig.server(None).await;
        let person = Person::of(&rig);
        rig.gate.arm();
        let (written, ()) = tokio::join!(
            write.run(&server),
            rig.while_held(person.move_to(KEY, taken_to(private)))
        );
        assert_eq!(rig.gate.reaches(), 1, "{write:?}: one write is held");
        let refusal = written.expect_err("a stale card must not land");
        assert_fixed_drift(write.tool(), refusal);
    }
}

#[tokio::test]
async fn write_route_drift_on_a_move_reads_alike() {
    assert_loses_in_fixed_words(RacedWrite::Move).await;
}

#[tokio::test]
async fn write_route_drift_on_an_archive_reads_alike() {
    assert_loses_in_fixed_words(RacedWrite::Archive).await;
}

#[tokio::test]
async fn write_route_drift_on_a_restore_reads_alike() {
    assert_loses_in_fixed_words(RacedWrite::Restore).await;
}

#[tokio::test]
async fn write_route_drift_on_a_text_edit_reads_alike() {
    assert_loses_in_fixed_words(RacedWrite::EditText).await;
}

#[tokio::test]
async fn write_route_drift_on_a_recipients_edit_reads_alike() {
    assert_loses_in_fixed_words(RacedWrite::EditRecipients).await;
}

#[tokio::test]
async fn write_route_drift_on_an_editors_edit_reads_alike() {
    assert_loses_in_fixed_words(RacedWrite::EditEditors).await;
}

#[tokio::test]
async fn write_route_drift_on_a_pin_reads_alike() {
    assert_loses_in_fixed_words(RacedWrite::Pin).await;
}

#[tokio::test]
async fn write_route_drift_on_a_style_reads_alike() {
    assert_loses_in_fixed_words(RacedWrite::Style).await;
}

#[tokio::test]
async fn write_route_drift_on_a_reparent_reads_alike() {
    assert_loses_in_fixed_words(RacedWrite::Reparent).await;
}

#[tokio::test]
async fn write_route_drift_on_a_delete_reads_alike() {
    // A delete writes nothing before its one retire, so the held write is that retire, and
    // it loses on the card's own anchored row like every other route here.
    assert_loses_in_fixed_words(RacedWrite::Delete).await;
}

/// A move to a place loses on the column's order row. The stored words would name that
/// column, and the row's id would too. The column goes private in the same pause.
#[tokio::test]
async fn write_route_drift_on_an_order_row_reads_alike() {
    for private in [false, true] {
        let mut rig = raced_rig().await;
        let server = rig.server(None).await;
        let person = Person::of(&rig);
        person.born_in("racedone", "secret", "text").await;
        person.born_in("racedtwo", "secret", "text").await;
        person.place("racedone", "secret", 0).await;
        person.place("racedtwo", "secret", 0).await;
        rig.gate.arm();
        let (moved, ()) = tokio::join!(
            server.run_card_move(CardMoveParams {
                position: Some(0),
                ..move_to("secret")
            }),
            rig.while_held(async {
                person.place("racedone", "secret", 0).await;
                if private {
                    rig.make_private("secret", true).await;
                }
            })
        );
        assert_eq!(rig.gate.reaches(), 1, "one write is held");
        let refusal = moved.expect_err("a stale order must not land");
        assert_lost_on(&refusal, WorkNodeKind::Order);
        assert_fixed_drift("hylla_card_move", refusal);
    }
}

/// A move loses on the row of the column it enters when another card enters first. The
/// stored words would name that column. The column goes private in the same pause.
#[tokio::test]
async fn write_route_drift_on_a_column_row_reads_alike() {
    for private in [false, true] {
        let mut rig = raced_rig().await;
        let server = rig.server(None).await;
        let person = Person::of(&rig);
        person.born_in("racedrival", "backlog", "text").await;
        rig.gate.arm();
        let (moved, ()) = tokio::join!(
            server.run_card_move(move_to("secret")),
            rig.while_held(async {
                person.move_to("racedrival", "secret").await;
                if private {
                    rig.make_private("secret", true).await;
                }
            })
        );
        assert_eq!(rig.gate.reaches(), 1, "one write is held");
        let refusal = moved.expect_err("a stale column must not land");
        assert_lost_on(&refusal, WorkNodeKind::Column);
        assert_fixed_drift("hylla_card_move", refusal);
    }
}

/// A new card loses on the row of the column it is written into, the same way.
#[tokio::test]
async fn write_route_drift_on_a_create_reads_alike() {
    for private in [false, true] {
        let mut rig = raced_rig().await;
        let server = rig.server(None).await;
        let person = Person::of(&rig);
        rig.gate.arm();
        let (made, ()) = tokio::join!(
            server.run_card_create(CardCreateParams {
                card_id: Some("racedmade".to_owned()),
                author: ASKER.into(),
                column: "secret".into(),
                title: "Mine".into(),
                body: "text".into(),
                ..Default::default()
            }),
            rig.while_held(async {
                person.move_to(KEY, "secret").await;
                if private {
                    rig.make_private("secret", true).await;
                }
            })
        );
        assert_eq!(rig.gate.reaches(), 1, "one write is held");
        let refusal = made.expect_err("a stale column must not land");
        assert_lost_on(&refusal, WorkNodeKind::Column);
        assert_fixed_drift("hylla_card_create", refusal);
    }
}

/// Removing a column marks its row, and a card entering first beats the mark. The first
/// write held is the line spending the person's yes, and it lands; the second is the mark.
#[tokio::test]
async fn write_route_drift_on_a_column_removal_reads_alike() {
    for private in [false, true] {
        let mut rig = raced_rig().await;
        let server = rig.server(None).await;
        let person = Person::of(&rig);
        let column = taken_to(private);
        let yes = yes_to_removing(&rig, column).await;
        rig.gate.arm();
        let (removed, ()) = tokio::join!(removing(&server, column, &yes), async {
            tokio::time::timeout(WAIT, rig.gate.reached())
                .await
                .expect("the yes was never spent");
            rig.gate.release();
            rig.while_held(person.move_to(KEY, column)).await;
        });
        assert_eq!(rig.gate.reaches(), 2, "the yes, then the mark");
        let refusal = removed.expect_err("a stale column stays");
        assert_lost_on(&refusal, WorkNodeKind::Column);
        assert_fixed_drift("hylla_board_column_change", refusal);
    }
}

/// A batch item that loses a race stops the batch, and its reply says so in the same words,
/// in the message and in the item's own outcome, code included.
async fn assert_batch_loses_in_fixed_words(item: BoardBatchItem, tool: &str) {
    for private in [false, true] {
        let mut rig = raced_rig().await;
        let server = rig.server(None).await;
        let person = Person::of(&rig);
        rig.gate.arm();
        let (written, ()) = tokio::join!(
            server.run_board_batch(BoardBatchParams {
                author: ASKER.into(),
                items: vec![item.clone()],
            }),
            rig.while_held(person.move_to(KEY, taken_to(private)))
        );
        assert_eq!(rig.gate.reaches(), 1, "{tool}: one write is held");
        let wire: rmcp::ErrorData = written.expect_err("a stale card must not land").into();
        let said = format!("`{tool}` refused: another writer changed it first");
        assert_eq!(
            &*wire.message,
            format!("`hylla_board_batch` stopped: item 0: {said}; no item landed")
        );
        assert_eq!(
            wire.data,
            Some(serde_json::json!({
                "hylla_error": "batch-incomplete",
                "items": [{
                    "index": 0,
                    "tool": tool,
                    "status": "failed",
                    "error": {"hylla_error": "drift", "message": said},
                }],
            }))
        );
        assert_eq!(wire.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
    }
}

#[tokio::test]
async fn write_route_drift_on_a_batch_move_reads_alike() {
    assert_batch_loses_in_fixed_words(
        BoardBatchItem::Move {
            card_key: KEY.into(),
            column: "secret".into(),
            position: None,
            ask: None,
        },
        "hylla_card_move",
    )
    .await;
}

#[tokio::test]
async fn write_route_drift_on_a_batch_archive_reads_alike() {
    assert_batch_loses_in_fixed_words(
        BoardBatchItem::Archive {
            card_key: KEY.into(),
        },
        "hylla_card_archive",
    )
    .await;
}

/// A settings request is not a card tool and has its own error type. It puts a card in the
/// column that asks the person, and that write can lose the column's row. It takes the
/// real dispatch, since it needs the client's name.
#[tokio::test(flavor = "multi_thread")]
async fn write_route_drift_on_a_settings_request_reads_alike() {
    use rmcp::ServiceExt as _;
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

    async fn send(writes: &mut tokio::io::DuplexStream, message: &serde_json::Value) {
        writes
            .write_all(format!("{message}\n").as_bytes())
            .await
            .expect("send");
        writes.flush().await.expect("flush");
    }
    async fn answer(reads: &mut BufReader<tokio::io::DuplexStream>) -> serde_json::Value {
        let mut line = String::new();
        reads.read_line(&mut line).await.expect("read");
        serde_json::from_str(&line).expect("one JSON message")
    }

    for private in [false, true] {
        let mut rig = raced_rig().await;
        let server = rig.server(None).await;
        let person = Person::of(&rig);
        let asking = hylla_work::board_columns(&rig.witness_settings)
            .await
            .expect("columns")
            .list()
            .iter()
            .find(|column| column.needs_human)
            .expect("a column that asks the person")
            .name
            .clone();
        let (mut writes, server_reads) = tokio::io::duplex(64 * 1024);
        let (server_writes, client_reads) = tokio::io::duplex(64 * 1024);
        let mut reads = BufReader::new(client_reads);
        let (running, ()) = tokio::join!(server.serve((server_reads, server_writes)), async {
            send(
                &mut writes,
                &serde_json::json!({
                    "jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {},
                        "clientInfo": {"name": ASKER, "version": "0.1.0"},
                    },
                }),
            )
            .await;
            let init = answer(&mut reads).await;
            assert_eq!(init["id"], serde_json::json!(1), "{init}");
            send(
                &mut writes,
                &serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            )
            .await;
        });
        let _running = running.expect("handshake");
        rig.gate.arm();
        send(
            &mut writes,
            &serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {
                    "name": "hylla_settings_attachment_limits_set",
                    "arguments": {"max_bytes": 9_000_000},
                },
            }),
        )
        .await;
        rig.while_held(async {
            person.move_to(KEY, &asking).await;
            if private {
                rig.make_private(&asking, true).await;
            }
        })
        .await;
        let reply = loop {
            let line = answer(&mut reads).await;
            if line["id"] == serde_json::json!(2) {
                break line;
            }
        };
        assert_eq!(rig.gate.reaches(), 1, "one write is held");
        assert_eq!(
            reply["error"],
            serde_json::json!({
                "code": -32603,
                "message": "could not put the request on the board: another writer changed it first; nothing was changed",
                "data": {"hylla_error": "settings-request-failed"},
            })
        );
    }
}

/// The agent's words sit where each refusal holding a work-graph error is said, so a drift
/// reaches no reply by another variant. Any other refusal keeps its own words.
#[tokio::test]
async fn write_route_every_refusal_holding_a_drift_says_the_fixed_sentence() {
    let rig = Rig::new().await;
    let id = rig
        .witness
        .id_for(WorkNodeKind::Card, KEY)
        .expect("card id");
    let drift = || WorkError::Drift {
        id: id.clone(),
        expected: uuid::Uuid::nil(),
        what: format!("another writer moved it to {HUSHED_COLUMN} first"),
    };
    assert_eq!(
        CardToolError::work("hylla_card_move", drift()).to_string(),
        "`hylla_card_move` failed: another writer changed it first"
    );
    assert_eq!(
        CardToolError::NeedsYouNotRaised {
            tool: "hylla_card_move",
            card_id: "k".into(),
            column: "c".into(),
            source: Box::new(drift()),
        }
        .to_string(),
        "`hylla_card_move`: card `k` is now in `c`, but the question asking the developer about it was not written: another writer changed it first; ask it with hylla_question_ask"
    );
    assert_eq!(
        CardToolError::BatchItem {
            batch: "hylla_board_batch",
            index: 0,
            source: Box::new(CardToolError::refused_or_work("hylla_card_move", drift())),
        }
        .to_string(),
        "`hylla_board_batch` item 0 refused, so nothing was written: `hylla_card_move` refused: another writer changed it first"
    );
    let named = || WorkError::UnknownRef { id: id.clone() };
    assert_eq!(
        CardToolError::refused_or_work("hylla_card_move", named()).to_string(),
        format!("`hylla_card_move` refused: {}", named())
    );
}

/// Every filter `hylla_board_get` takes with no card named, read card by card
/// and from the whole graph: the two replies, or the two refusals, as text.
async fn board_reads_agree(server: &HyllaServer, since: &[Option<i64>]) {
    let mut compared = 0;
    for limit in [None, Some(0), Some(1), Some(2), Some(3), Some(100)] {
        for include_archived in [false, true] {
            for columns in [
                None,
                Some(Vec::new()),
                Some(vec!["backlog".to_owned()]),
                Some(vec!["secret".to_owned()]),
            ] {
                for include_threads in [Some(true), None] {
                    for changed_since in since {
                        let params = || BoardGetParams {
                            limit,
                            include_archived,
                            columns: columns.clone(),
                            card_ids: None,
                            changed_since: *changed_since,
                            include_threads,
                            include_position: Some(true),
                        };
                        let text = |read: Result<BoardOutput, CardToolError>| {
                            read.map(|out| serde_json::to_string(&out).expect("json"))
                                .map_err(|error| error.to_string())
                        };
                        // Forced: a board this small is mostly served by the whole-graph read.
                        let scoped = text(server.run_board_get_scoped(params()).await);
                        let whole = text(server.run_board_get_whole(params()).await);
                        assert_eq!(
                            text(server.run_board_get(params()).await),
                            whole,
                            "the served read: limit {limit:?}, archived {include_archived}, \
                             columns {columns:?}, threads {include_threads:?}, changed since \
                             {changed_since:?}"
                        );
                        assert_eq!(
                            scoped, whole,
                            "limit {limit:?}, archived {include_archived}, columns {columns:?}, \
                             threads {include_threads:?}, changed since {changed_since:?}"
                        );
                        compared += 1;
                    }
                }
            }
        }
    }
    assert_eq!(compared, 6 * 2 * 4 * 2 * since.len());
}

async fn latest_board_update(server: &HyllaServer) -> i64 {
    let every = server
        .run_board_get(BoardGetParams {
            include_archived: true,
            ..BoardGetParams::default()
        })
        .await
        .expect("the whole board");
    every
        .cards
        .iter()
        .map(|card| card.updated_seq)
        .max()
        .expect("cards")
}

// Let nextest schedule each filter matrix separately. Each after-write case
// reads its own cursor before the write, never one from another fixture.
enum WritePhase {
    Before,
    After,
}

#[tokio::test]
async fn board_get_agrees_on_a_varied_legacy_board_before_a_write() {
    varied_board_reads(BoardFormat::Legacy, WritePhase::Before).await;
}

#[tokio::test]
async fn board_get_agrees_on_a_varied_legacy_board_after_a_write() {
    varied_board_reads(BoardFormat::Legacy, WritePhase::After).await;
}

#[tokio::test]
async fn board_get_agrees_on_a_varied_compact_board_before_a_write() {
    varied_board_reads(BoardFormat::Compact, WritePhase::Before).await;
}

#[tokio::test]
async fn board_get_agrees_on_a_varied_compact_board_after_a_write() {
    varied_board_reads(BoardFormat::Compact, WritePhase::After).await;
}

/// `hylla_board_get` with no card named reads only the rows of the cards it
/// returns, and says byte for byte what the whole-graph read says: on a board with
/// a private column, a card renamed there before it left, archived cards in a
/// public and a private column, sub-cards under a public and a private parent, an
/// answered and an open question, a linked file, a link to a private card and a
/// pinned card, a card with a settings decision ahead of its row, and a run's step
/// card in a public and in a private column, under every filter, before and after a
/// write between two calls, on both board-file formats.
/// Card speed-3-card-scoped-reads-2026-11-12.
async fn varied_board_reads(format: BoardFormat, phase: WritePhase) {
    let mut rig = Rig::new_as(format).await;
    assert_eq!(rig.witness.format(), format, "the board's format");
    let server = rig.server(None).await;
    let person = Person::of(&rig);
    // At opt-level 0 the poll frame keeps space for each write's temporary
    // future. Construct it inside the helper as well as boxing it, so that
    // space is gone before we poll the nested board writes.
    fn write<F: Future>(make: impl FnOnce() -> F) -> std::pin::Pin<Box<F>> {
        Box::pin(make())
    }

    let seed_cards = async || {
        let seed_private = async || {
            rig.make_private("secret", true).await;
            write(|| person.born_in("hidden", "secret", "hidden body")).await;
            write(|| person.comment("hidden", "hidden-note", "hidden words", &["orch"])).await;
            write(|| person.born_in("was-secret", "secret", "first text")).await;
            write(|| {
                person.rename_with_text("was-secret", "Renamed while private", "private-era text")
            })
            .await;
            write(|| person.move_to("was-secret", "backlog")).await;
        };
        write(seed_private).await;
        write(|| person.born_in("parent", "backlog", "parent body")).await;
        write(|| person.born_in("child", "backlog", "child body")).await;
        let parent = person.card("parent").await.id;
        write(|| person.put_under("child", &parent)).await;
        let hidden = person.card("hidden").await.id;
        write(|| person.born_in("under-hidden", "backlog", "under a private card")).await;
        write(|| person.put_under("under-hidden", &hidden)).await;
        write(|| person.born_in("old", "backlog", "old body")).await;
        write(|| person.comment("old", "old-note", "a note on an old card", &[])).await;
        write(|| person.archive("old")).await;
        write(|| person.born_in("old-hidden", "secret", "old and private")).await;
        write(|| person.archive("old-hidden")).await;
        (parent, hidden)
    };
    let (parent, hidden) = write(seed_cards).await;
    let seed_questions = async || {
        let asked = |key: &str, title: &str| hylla_work::NewQuestion {
            key: key.to_owned(),
            author: Author::new("orch").expect("author"),
            title: title.to_owned(),
            body: "a question".to_owned(),
            refs: Vec::new(),
            to: Vec::new(),
            terminal: None,
        };
        let target = person.card(KEY).await;
        let answered = person
            .work
            .ask(
                &target.id,
                asked("answered", "Ship it?"),
                &person.limits,
                &[],
            )
            .await
            .expect("question");
        person
            .work
            .answer(&answered, Person::me(), "yes")
            .await
            .expect("answer");
        person
            .work
            .ask(&parent, asked("open", "Which one?"), &person.limits, &[])
            .await
            .expect("open question");
    };
    write(seed_questions).await;
    let _project = person.link_a_file(&rig, "parent").await;
    person.link_a_card(&rig, KEY, &hidden).await;
    person.pin("child").await;
    let seed_decision_and_run = async || {
        // Decided in `settings.db` alone: the card's row and number do not move.
        person.born_in("decided", "backlog", "decided body").await;
        let request = asked_on(&rig, "decided").await;
        hylla_work::settings_request::record(
            &rig.witness,
            &rig.witness_settings,
            &request.id,
            &Person::me(),
            hylla_settings::SettingsDecision::Deny { comment: None },
            None,
        )
        .await
        .expect("recorded ahead of the board");
        // A run's step cards hold their column in their body.
        let orch = Author::new("orch").expect("author");
        let run = person
            .work
            .create(
                hylla_work::NewWorkNode {
                    kind: WorkNodeKind::Run,
                    key: "run1".into(),
                    author: orch.clone(),
                    body: "wf".into(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("run");
        for (key, column) in [
            ("run1:open-step", "backlog"),
            ("run1:hidden-step", "secret"),
        ] {
            person
                .work
                .create(
                    hylla_work::NewWorkNode {
                        kind: WorkNodeKind::Card,
                        key: key.into(),
                        author: orch.clone(),
                        body: column.into(),
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::StepOf, run.id.clone())],
                )
                .await
                .expect("step card");
        }
    };
    write(seed_decision_and_run).await;

    if matches!(phase, WritePhase::Before) {
        board_reads_agree(&server, &[None, Some(0)]).await;
    }
    let latest = latest_board_update(&server).await;
    // The fixture holds what the replies are compared on.
    let every = server
        .run_board_get_whole(BoardGetParams {
            include_archived: true,
            include_threads: Some(true),
            ..BoardGetParams::default()
        })
        .await
        .expect("the whole board");
    let keys: Vec<&str> = every.cards.iter().map(|c| c.card_id.as_str()).collect();
    for key in [
        KEY,
        "was-secret",
        "parent",
        "child",
        "under-hidden",
        "old",
        "decided",
        "run1:open-step",
    ] {
        assert!(keys.contains(&key), "{key} in {keys:?}");
    }
    for key in ["hidden", "old-hidden", "run1:hidden-step"] {
        assert!(!keys.contains(&key), "{key} is private: {keys:?}");
    }
    let card = |key: &str| {
        every
            .cards
            .iter()
            .find(|c| c.card_id == key)
            .expect("on the board")
    };
    assert_eq!(card("child").parent_card_id.as_deref(), Some("parent"));
    assert_eq!(card("under-hidden").parent_card_id, None);
    assert!(card("old").archived);
    assert!(card("child").pinned);
    assert!(!card("parent").attachments.is_empty(), "the linked file");
    assert_eq!(card(KEY).questions.len(), 1);
    assert!(!card(KEY).questions[0].answers.is_empty(), "answered");
    assert!(card("parent").questions[0].open, "open");
    let decided = card("decided").column.as_deref();
    assert!(
        decided.is_some() && decided != Some("backlog"),
        "the decision ahead shows the card where it goes: {decided:?}"
    );

    if matches!(phase, WritePhase::Before) {
        return;
    }

    // A write between two calls: only what changed since is returned, and the
    // card whose decision is ahead of its unchanged row.
    person
        .comment("child", "later-note", "a later note", &[])
        .await;
    board_reads_agree(&server, &[None, Some(0), Some(latest)]).await;
    let later = latest_board_update(&server).await;
    assert!(later > latest, "the write moved the board on");
    let changed = server
        .run_board_get(BoardGetParams {
            changed_since: Some(latest),
            ..BoardGetParams::default()
        })
        .await
        .expect("changed since");
    let mut changed: Vec<&str> = changed.cards.iter().map(|c| c.card_id.as_str()).collect();
    changed.sort_unstable();
    assert_eq!(changed, vec!["child", "decided"]);
}

#[path = "card_board_change_tests.rs"]
mod board_change_tests;
