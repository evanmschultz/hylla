//! Whom the pickers offer: the sessions an agent holds now, then the person,
//! then the declared defaults. Real SQLite for the settings; the lock read is
//! a stand-in, or a lock this process takes, so no session or process is
//! started. That the board read carries the list is proved in `hylla-fe-api`.

use camino::Utf8PathBuf;
use hylla_settings::{
    AgentTypeDeclaration, AgentTypeFreshOrKept, BoardAliases, BoardRecipients, NewAgentRecord,
    SettingsDb, SettingsError, ShortId, WhenCutOff,
};
use hylla_work::queue_holder::{HolderObservation, HolderUnknown};
use hylla_work::{DEVELOPER, NamesOffered};
use time::OffsetDateTime;

/// Settings with one stored agent type and the shipped `board.sessions`
/// window, and that type's id.
async fn settings_with_type() -> (SettingsDb, String) {
    let db = SettingsDb::open_in_memory().await.expect("settings");
    let type_id = with_window_and_type(&db).await;
    (db, type_id)
}

/// Declares the shipped window in `db` and stores one agent type, and returns
/// its id.
async fn with_window_and_type(db: &SettingsDb) -> String {
    db.seed_default_board_sessions().await.expect("window");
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

/// Ends the starting agent `id`: living first, then ended.
async fn ended(db: &SettingsDb, id: &ShortId) {
    db.agent_record_mark_living(id).await.expect("living");
    db.agent_record_mark_ended(id, at(1_800_000_100))
        .await
        .expect("ended");
}

/// Binds each of `list` as a session connected now.
async fn bound(db: &SettingsDb, list: &[&str]) {
    for name in list {
        db.board_identity_bind(name, &format!("u-{name}"))
            .await
            .expect("bound");
    }
}

/// Binds `name` as a session last seen long before any window.
async fn bound_long_ago(db: &SettingsDb, name: &str) {
    bound(db, &[name]).await;
    let long_ago = "2026-01-01T00:00:00Z";
    db.setting_set(
        &format!("{}{name}", hylla_settings::BOARD_IDENTITY_KEY_PREFIX),
        &serde_json::json!({"uuid": format!("u-{name}"), "bound_at": long_ago,
                            "last_seen": long_ago}),
    )
    .await
    .expect("an old session");
}

async fn defaults(db: &SettingsDb, list: &[&str]) {
    db.board_recipients_set(&BoardRecipients {
        default: names(list),
    })
    .await
    .expect("defaults");
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// A lock read that finds every lock free.
fn all_free(_: &[String]) -> HolderObservation {
    HolderObservation::Free
}

/// A lock read that finds no lock file for any session.
fn no_lock_file(_: &[String]) -> HolderObservation {
    HolderObservation::Unknown(HolderUnknown::Missing)
}

async fn offered_by<L>(db: &SettingsDb, lock: L) -> NamesOffered
where
    L: Fn(&[String]) -> HolderObservation,
{
    hylla_work::names_offered_by(db, Some(lock))
        .await
        .expect("read")
}

#[tokio::test]
async fn names_offered_while_a_record_holds_the_name_and_not_after_it_ends() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["builder-1"]).await;
    let id = started(&db, &type_id, "aaaaaa", "builder-1").await;
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&["builder-1", DEVELOPER]),
        "a starting agent's name is offered"
    );
    ended(&db, &id).await;
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&[DEVELOPER]),
        "an ended agent's name is hidden"
    );
}

#[tokio::test]
async fn names_offered_by_a_held_lock_and_not_by_a_free_one_or_no_lock_file() {
    let (db, _) = settings_with_type().await;
    bound(&db, &["live", "gone", "never"]).await;
    let lock = |session: &[String]| match session[0].as_str() {
        "live" => HolderObservation::Held,
        "gone" => HolderObservation::Free,
        _ => HolderObservation::Unknown(HolderUnknown::Missing),
    };
    assert_eq!(
        offered_by(&db, lock).await.offered,
        names(&["live", DEVELOPER]),
        "a free lock and a lock never made both mean no live session"
    );
}

#[tokio::test]
async fn names_offered_when_the_lock_cannot_tell() {
    let (db, _) = settings_with_type().await;
    bound(&db, &["io", "other", "unread"]).await;
    let lock = |session: &[String]| match session[0].as_str() {
        "io" => HolderObservation::Unknown(HolderUnknown::Io {
            operation: "query lock",
            code: Some(5),
        }),
        "other" => HolderObservation::Unknown(HolderUnknown::UnsupportedPlatform),
        _ => HolderObservation::Unknown(HolderUnknown::IdentityChanged),
    };
    assert_eq!(
        offered_by(&db, lock).await.offered,
        names(&["io", "other", "unread", DEVELOPER]),
        "a lock that cannot be read is never read as free"
    );
}

/// With no folder the locks cannot tell, so the window decides; a record
/// holding the name still offers a session outside it.
#[tokio::test]
async fn names_offered_with_no_lock_folder_offer_every_bound_session_in_the_window() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["orch", "planner"]).await;
    bound_long_ago(&db, "old").await;
    let read_db = &db;
    let offered = move || async move {
        hylla_work::names_offered(read_db, None)
            .await
            .expect("read")
            .offered
    };
    assert_eq!(
        offered().await,
        names(&["orch", "planner", DEVELOPER]),
        "with no folder the locks cannot tell, unlike a folder with no lock file; \
         a session outside the window is not offered"
    );
    started(&db, &type_id, "aaaaaa", "old").await;
    assert_eq!(
        offered().await,
        names(&["old", "orch", "planner", DEVELOPER]),
        "a record holding the name wins over the window"
    );
}

/// A lock that cannot be read leaves the choice to the window; a record
/// holding the name still offers a session outside it.
#[tokio::test]
async fn names_offered_when_the_lock_cannot_tell_only_in_the_window() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["recent"]).await;
    bound_long_ago(&db, "old").await;
    let unreadable = |_: &[String]| {
        HolderObservation::Unknown(HolderUnknown::Io {
            operation: "query lock",
            code: Some(5),
        })
    };
    assert_eq!(
        offered_by(&db, unreadable).await.offered,
        names(&["recent", DEVELOPER]),
        "the session inside the window is offered; the one outside is not"
    );
    started(&db, &type_id, "aaaaaa", "old").await;
    assert_eq!(
        offered_by(&db, unreadable).await.offered,
        names(&["old", "recent", DEVELOPER]),
        "a record holding the name wins over the window"
    );
}

#[tokio::test]
async fn names_offered_again_when_a_new_record_takes_the_name() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["builder-1"]).await;
    let first = started(&db, &type_id, "aaaaaa", "builder-1").await;
    ended(&db, &first).await;
    assert_eq!(offered_by(&db, all_free).await.offered, names(&[DEVELOPER]));
    started(&db, &type_id, "bbbbbb", "builder-1").await;
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&["builder-1", DEVELOPER]),
        "the name comes back with the new agent"
    );
}

#[tokio::test]
async fn names_offered_always_the_person_and_each_default() {
    let (db, _) = settings_with_type().await;
    bound(&db, &["orch", "planner"]).await;
    defaults(&db, &["planner", "valv"]).await;
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&[DEVELOPER, "planner", "valv"]),
        "a default nobody holds is still offered, after the person"
    );
}

#[tokio::test]
async fn names_offered_a_held_default_once_in_the_sessions_place() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["orch", "planner"]).await;
    defaults(&db, &["planner"]).await;
    started(&db, &type_id, "aaaaaa", "planner").await;
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&["planner", DEVELOPER]),
        "each name once, the held session first"
    );
}

/// A record or a lock under an older name holds the current one; the older
/// name itself is offered only as an alias.
#[tokio::test]
async fn names_offered_under_another_name_of_the_same_session() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["builder-new", "reviewer-new"]).await;
    let sessions = tempfile::tempdir().expect("sessions");
    db.board_aliases_set(
        sessions.path(),
        &BoardAliases {
            aliases: [
                ("builder-old", "builder-new"),
                ("reviewer-old", "reviewer-new"),
            ]
            .into_iter()
            .map(|(old, new)| (old.to_owned(), new.to_owned()))
            .collect(),
        },
    )
    .await
    .expect("aliases");
    defaults(&db, &["reviewer-old"]).await;
    let seen = std::sync::Mutex::new(Vec::new());
    let old_lock_held = |session: &[String]| {
        seen.lock().expect("seen").push(session.to_vec());
        if session.iter().any(|n| n == "builder-old") {
            HolderObservation::Held
        } else {
            HolderObservation::Free
        }
    };
    let read = offered_by(&db, old_lock_held).await;
    assert_eq!(
        read.offered,
        names(&["builder-new", DEVELOPER, "reviewer-new"]),
        "the lock held under the old name holds the current one; a default by \
         its old name is offered by its current one"
    );
    assert_eq!(
        *seen.lock().expect("seen"),
        [
            names(&["builder-new", "builder-old"]),
            names(&["reviewer-new", "reviewer-old"])
        ]
    );
    assert_eq!(
        read.aliases.get("builder-old").map(String::as_str),
        Some("builder-new")
    );
    started(&db, &type_id, "aaaaaa", "reviewer-old").await;
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&["reviewer-new", DEVELOPER]),
        "a record under the old name holds the current one"
    );
}

#[tokio::test]
async fn names_offered_never_a_held_name_no_session_binds() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["orch"]).await;
    started(&db, &type_id, "aaaaaa", "builder-1").await;
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&[DEVELOPER]),
        "a record's name is offered only once it is a bound board identity"
    );
}

/// Holding decides who is offered; the window alone decides who may be
/// removed.
#[tokio::test]
async fn names_offered_leave_the_removable_sessions_to_the_window() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["recent"]).await;
    bound_long_ago(&db, "old").await;
    let removable = names(&["recent"]);
    let read = offered_by(&db, all_free).await;
    assert_eq!(read.offered, names(&[DEVELOPER]));
    assert_eq!(read.removable, removable, "nobody holds a name");
    started(&db, &type_id, "aaaaaa", "old").await;
    let read = offered_by(&db, all_free).await;
    assert_eq!(
        read.offered,
        names(&["old", DEVELOPER]),
        "a session outside the window is offered while it is held"
    );
    assert_eq!(read.removable, removable, "holding changes no removal");
}

/// A stored agent state this build does not know makes the records
/// unreadable. The list is then the window's sessions, not empty and not an
/// error, and says why.
#[tokio::test]
async fn names_offered_fall_back_to_the_window_when_the_records_cannot_be_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
    let db = SettingsDb::open(&path).await.expect("settings");
    let type_id = with_window_and_type(&db).await;
    bound(&db, &["builder-1", "planner"]).await;
    bound_long_ago(&db, "old").await;
    started(&db, &type_id, "aaaaaa", "builder-1").await;
    rusqlite::Connection::open(path.as_std_path())
        .expect("a plain connection")
        .execute(
            "UPDATE agent_records SET state = 'paused' WHERE short_id = 'aaaaaa'",
            [],
        )
        .expect("a word written around the store");

    let read = offered_by(&db, no_lock_file).await;
    assert_eq!(
        read.offered,
        names(&["builder-1", "planner", DEVELOPER]),
        "the window's sessions, as the list was before holding decided it"
    );
    assert_eq!(read.removable, names(&["builder-1", "planner"]));
    assert!(
        matches!(&read.held_unread, Some(SettingsError::UnknownAgentState { short_id }) if short_id == "aaaaaa"),
        "{:?}",
        read.held_unread
    );
}

#[tokio::test]
async fn names_offered_a_readable_board_says_nothing_went_unread() {
    let (db, _) = settings_with_type().await;
    bound(&db, &["orch"]).await;
    assert!(offered_by(&db, all_free).await.held_unread.is_none());
}

/// The real lock read in a folder: no lock file is not held, a lock this
/// process takes is held, and a released one is free. The lock read answers
/// only on macOS.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn names_offered_read_the_board_name_locks_in_the_folder() {
    let (db, _) = settings_with_type().await;
    bound(&db, &["orch"]).await;
    let sessions = tempfile::tempdir().expect("lock folder");
    let (db, dir) = (&db, sessions.path());
    let offered = move || async move {
        hylla_work::names_offered(db, Some(dir))
            .await
            .expect("read")
            .offered
    };
    assert_eq!(offered().await, names(&[DEVELOPER]), "no lock file");
    let live = hylla_settings::claim_board_name(sessions.path(), "orch").expect("live");
    assert_eq!(offered().await, names(&["orch", DEVELOPER]), "a held lock");
    drop(live);
    assert_eq!(offered().await, names(&[DEVELOPER]), "a released lock");
}
