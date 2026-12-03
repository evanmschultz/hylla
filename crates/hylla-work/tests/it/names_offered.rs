//! Whom the pickers offer: the sessions whose lock is held now or cannot be
//! read, then the person, then the declared defaults not proven ended. A name
//! is offered only when a send would accept it. Real SQLite for the settings;
//! the lock read is a stand-in, or a lock this process takes, so no session or
//! process is started. That the board read carries the list is proved in
//! `hylla-fe-api`.

use camino::Utf8PathBuf;
use hylla_settings::{
    AgentTypeDeclaration, AgentTypeFreshOrKept, BoardAliases, BoardRecipients, NewAgentRecord,
    SettingsDb, SettingsError, ShortId, WhenCutOff,
};
use hylla_work::queue_holder::{HolderUnknown, NameLock};
use hylla_work::{DEVELOPER, NamesOffered, SendTerms};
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

/// A lock read that finds a lock file and none held, for every name.
fn all_free(_: &[String]) -> NameLock {
    NameLock::Free
}

/// A lock read that finds every lock held.
fn all_held(_: &[String]) -> NameLock {
    NameLock::Held
}

/// A lock read that finds no lock file for any name.
fn no_lock_file(_: &[String]) -> NameLock {
    NameLock::NoLockFile
}

async fn offered_by<L>(db: &SettingsDb, lock: L) -> NamesOffered
where
    L: Fn(&[String]) -> NameLock,
{
    hylla_work::names_offered_by(db, lock).await.expect("read")
}

/// It fails when a record alone offers a name, or a record and a held lock
/// do not offer a session outside the window.
#[tokio::test]
async fn names_offered_by_a_record_and_a_held_lock_and_not_by_a_record_alone() {
    let (db, type_id) = settings_with_type().await;
    bound_long_ago(&db, "builder-1").await;
    let id = started(&db, &type_id, "aaaaaa", "builder-1").await;
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&[DEVELOPER]),
        "a record whose lock file is there and free offers nothing"
    );
    assert_eq!(
        offered_by(&db, no_lock_file).await.offered,
        names(&[DEVELOPER]),
        "a record with no lock file offers nothing"
    );
    assert_eq!(
        offered_by(&db, all_held).await.offered,
        names(&["builder-1", DEVELOPER]),
        "a record makes a session outside the window one to look at; its held lock offers it"
    );
    ended(&db, &id).await;
    assert_eq!(
        offered_by(&db, all_held).await.offered,
        names(&[DEVELOPER]),
        "with no record a session outside the window is not looked at"
    );
}

#[tokio::test]
async fn names_offered_by_a_held_lock_and_not_by_a_free_one_or_no_lock_file() {
    let (db, _) = settings_with_type().await;
    bound(&db, &["live", "gone", "never"]).await;
    let lock = |session: &[String]| match session[0].as_str() {
        "live" => NameLock::Held,
        "gone" => NameLock::Free,
        _ => NameLock::NoLockFile,
    };
    assert_eq!(
        offered_by(&db, lock).await.offered,
        names(&["live", DEVELOPER]),
        "a free lock is refused on a send, and no lock file means the session never ran here"
    );
}

#[tokio::test]
async fn names_offered_when_the_lock_cannot_tell() {
    let (db, _) = settings_with_type().await;
    bound(&db, &["io", "other", "unread"]).await;
    let lock = |session: &[String]| match session[0].as_str() {
        "io" => NameLock::Unread(HolderUnknown::Io {
            operation: "query lock",
            code: Some(5),
        }),
        "other" => NameLock::Unread(HolderUnknown::UnsupportedPlatform),
        _ => NameLock::Unread(HolderUnknown::IdentityChanged),
    };
    assert_eq!(
        offered_by(&db, lock).await.offered,
        names(&["io", "other", "unread", DEVELOPER]),
        "a lock that cannot be read is offered, as a send stores the message with a note"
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
        "with no folder no lock can be read, unlike a folder with no lock file; \
         a session outside the window is not looked at"
    );
    started(&db, &type_id, "aaaaaa", "old").await;
    assert_eq!(
        offered().await,
        names(&["old", "orch", "planner", DEVELOPER]),
        "a record makes a session outside the window one to look at"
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
        NameLock::Unread(HolderUnknown::Io {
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
        "a record makes a session outside the window one to look at"
    );
}

/// It fails when a new record alone brings a name back, or a new agent that
/// holds the lock does not.
#[tokio::test]
async fn names_offered_again_when_a_new_agent_takes_the_name_and_its_lock() {
    let (db, type_id) = settings_with_type().await;
    bound_long_ago(&db, "builder-1").await;
    let first = started(&db, &type_id, "aaaaaa", "builder-1").await;
    ended(&db, &first).await;
    assert_eq!(offered_by(&db, all_free).await.offered, names(&[DEVELOPER]));
    started(&db, &type_id, "bbbbbb", "builder-1").await;
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&[DEVELOPER]),
        "a new record alone, with the old lock file still free, offers nothing"
    );
    assert_eq!(
        offered_by(&db, all_held).await.offered,
        names(&["builder-1", DEVELOPER]),
        "the name comes back once the new agent holds its lock"
    );
}

/// It fails when the person is not always offered, when its lock is read, or
/// when a default is offered that a send would skip, or not offered that a
/// send would take.
#[tokio::test]
async fn names_offered_always_the_person_and_each_default_a_send_would_take() {
    let (db, _) = settings_with_type().await;
    defaults(&db, &["d-held", "d-free", "d-never", "d-unread"]).await;
    let seen = std::sync::Mutex::new(Vec::new());
    let lock = |session: &[String]| {
        seen.lock().expect("seen").push(session.to_vec());
        match session[0].as_str() {
            "d-held" => NameLock::Held,
            "d-free" => NameLock::Free,
            "d-never" => NameLock::NoLockFile,
            _ => NameLock::Unread(HolderUnknown::UnsupportedPlatform),
        }
    };
    assert_eq!(
        offered_by(&db, lock).await.offered,
        names(&[DEVELOPER, "d-held", "d-never", "d-unread"]),
        "a default whose lock file is there and free is not offered; one that never ran is"
    );
    assert!(
        seen.lock()
            .expect("seen")
            .iter()
            .all(|session| !session.iter().any(|n| n == DEVELOPER)),
        "the person's lock is never read"
    );
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&[DEVELOPER]),
        "the person is offered whatever the locks read"
    );
}

#[tokio::test]
async fn names_offered_a_held_default_once_in_the_sessions_place() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["orch", "planner"]).await;
    defaults(&db, &["planner"]).await;
    started(&db, &type_id, "aaaaaa", "planner").await;
    let planner_held = |session: &[String]| {
        if session[0] == "planner" {
            NameLock::Held
        } else {
            NameLock::Free
        }
    };
    assert_eq!(
        offered_by(&db, planner_held).await.offered,
        names(&["planner", DEVELOPER]),
        "each name once, the held session first"
    );
}

/// A lock held under an older name offers the current one; a record under an
/// older name makes the session one to look at, and its lock decides. The
/// older name itself is offered only as an alias.
#[tokio::test]
async fn names_offered_under_another_name_of_the_same_session() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["builder-new", "reviewer-new"]).await;
    bound_long_ago(&db, "lead-new").await;
    let sessions = tempfile::tempdir().expect("sessions");
    db.board_aliases_set(
        sessions.path(),
        &BoardAliases {
            aliases: [
                ("builder-old", "builder-new"),
                ("reviewer-old", "reviewer-new"),
                ("lead-old", "lead-new"),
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
        if session
            .iter()
            .any(|n| n == "builder-old" || n == "reviewer-old")
        {
            NameLock::Held
        } else {
            NameLock::NoLockFile
        }
    };
    let read = offered_by(&db, old_lock_held).await;
    assert_eq!(
        read.offered,
        names(&["builder-new", "reviewer-new", DEVELOPER]),
        "a lock held under the old name offers the current one; the default by \
         its old name is the same session, offered once in the sessions' place"
    );
    assert_eq!(
        *seen.lock().expect("seen"),
        [
            names(&["builder-new", "builder-old"]),
            names(&["reviewer-new", "reviewer-old"]),
            names(&["reviewer-new", "reviewer-old"])
        ],
        "each session's names and the default's, current name first; lead-new is \
         outside the window with no record, so not looked at"
    );
    assert_eq!(
        read.aliases.get("builder-old").map(String::as_str),
        Some("builder-new")
    );
    started(&db, &type_id, "aaaaaa", "lead-old").await;
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&[DEVELOPER]),
        "a record under the old name alone offers nothing"
    );
    let lead_held = |session: &[String]| {
        if session.iter().any(|n| n == "lead-old") {
            NameLock::Held
        } else {
            NameLock::Free
        }
    };
    assert_eq!(
        offered_by(&db, lead_held).await.offered,
        names(&["lead-new", DEVELOPER]),
        "a record under the old name makes the session one to look at; its held lock offers \
         the current name"
    );
}

#[tokio::test]
async fn names_offered_never_a_held_name_no_session_binds() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["orch"]).await;
    started(&db, &type_id, "aaaaaa", "builder-1").await;
    assert_eq!(
        offered_by(&db, all_held).await.offered,
        names(&["orch", DEVELOPER]),
        "a record's name is offered only once it is a bound board identity, even held"
    );
}

/// The locks decide who is offered; the window alone decides who may be
/// removed.
#[tokio::test]
async fn names_offered_leave_the_removable_sessions_to_the_window() {
    let (db, type_id) = settings_with_type().await;
    bound(&db, &["recent"]).await;
    bound_long_ago(&db, "old").await;
    let removable = names(&["recent"]);
    let read = offered_by(&db, all_free).await;
    assert_eq!(read.offered, names(&[DEVELOPER]));
    assert_eq!(read.removable, removable, "no lock is held");
    started(&db, &type_id, "aaaaaa", "old").await;
    let read = offered_by(&db, all_held).await;
    assert_eq!(
        read.offered,
        names(&["old", "recent", DEVELOPER]),
        "a session outside the window is offered while a record holds it and its lock is held"
    );
    assert_eq!(read.removable, removable, "holding changes no removal");
}

/// A stored agent state this build does not know makes the records
/// unreadable. Only the window's sessions are then looked at, their locks
/// still decide, and the read says why; it is not an error.
#[tokio::test]
async fn names_offered_fall_back_to_the_window_when_the_records_cannot_be_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
    let db = SettingsDb::open(&path).await.expect("settings");
    let type_id = with_window_and_type(&db).await;
    bound(&db, &["builder-1", "planner"]).await;
    bound_long_ago(&db, "old").await;
    started(&db, &type_id, "aaaaaa", "builder-1").await;
    started(&db, &type_id, "bbbbbb", "old").await;
    rusqlite::Connection::open(path.as_std_path())
        .expect("a plain connection")
        .execute(
            "UPDATE agent_records SET state = 'paused' WHERE short_id = 'aaaaaa'",
            [],
        )
        .expect("a word written around the store");

    let read = offered_by(&db, all_held).await;
    assert_eq!(
        read.offered,
        names(&["builder-1", "planner", DEVELOPER]),
        "the window's sessions whose locks are held; old's record cannot be read, so old is \
         not looked at"
    );
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&[DEVELOPER]),
        "the locks still decide"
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

/// The real lock read in a folder: no lock file is not offered, a lock this
/// process takes is, a released one (a free lock file) is not, and a folder
/// that is not there means nobody holds any name, so it reads as no lock file
/// and offers what an empty folder offers. The lock read answers only on macOS.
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
    let absent = sessions.path().join("absent");
    assert_eq!(
        hylla_work::names_offered(db, Some(&absent))
            .await
            .expect("read")
            .offered,
        names(&[DEVELOPER]),
        "a sessions folder that is not there reads as no lock file, as an empty one does"
    );
}

/// It fails when a lost record offers a name whose lock is free, or does not
/// offer one whose lock is held. The lock read answers only on macOS, where the
/// lost pass proves a host gone.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn names_offered_a_lost_record_only_while_its_lock_is_held() {
    let (db, type_id) = settings_with_type().await;
    bound_long_ago(&db, "b-lost").await;
    let hosts = tempfile::tempdir().expect("hosts");
    let host = hylla_settings::AgentHost::claim(hosts.path()).expect("claim");
    let agent = NewAgentRecord {
        short_id: ShortId::parse("cccccc").expect("a short id"),
        name: "b-lost".to_owned(),
        type_id,
        terminal: None,
        start_folder: Utf8PathBuf::from("/agents/cccccc"),
        hylla_made_start_folder: true,
        working_folder: None,
        started_at: at(1_800_000_000),
        host: host.mark(),
    };
    db.agent_record_save(&agent).await.expect("saved");
    drop(host);
    let pass = db
        .agent_records_lost_pass(hosts.path(), None)
        .await
        .expect("pass");
    assert_eq!(pass.marked_lost.len(), 1, "{pass}");
    assert_eq!(
        offered_by(&db, all_free).await.offered,
        names(&[DEVELOPER]),
        "a lost record whose lock file is there and free"
    );
    assert_eq!(
        offered_by(&db, all_held).await.offered,
        names(&["b-lost", DEVELOPER]),
        "a lost record whose lock is held"
    );
}

/// It fails when the pickers offer a name a send refuses, for a session or a
/// default, under any lock state.
#[tokio::test]
async fn names_offered_never_a_name_a_send_refuses() {
    let (db, _) = settings_with_type().await;
    let states = ["held", "free", "none", "unread"];
    let sessions: Vec<String> = states.iter().map(|s| format!("s-{s}")).collect();
    let declared: Vec<String> = states.iter().map(|s| format!("d-{s}")).collect();
    for name in &sessions {
        bound(&db, &[name.as_str()]).await;
    }
    db.board_recipients_set(&BoardRecipients {
        default: declared.clone(),
    })
    .await
    .expect("defaults");
    let lock = |session: &[String]| match session[0].split_once('-').map(|(_, s)| s) {
        Some("held") => NameLock::Held,
        Some("free") => NameLock::Free,
        Some("none") => NameLock::NoLockFile,
        _ => NameLock::Unread(HolderUnknown::UnsupportedPlatform),
    };
    let offered = offered_by(&db, lock).await.offered;
    let board = db.board_names().await.expect("names");
    let others: Vec<String> = std::iter::once(DEVELOPER.to_owned())
        .chain(declared.iter().cloned())
        .collect();
    for name in sessions.iter().chain(&declared) {
        let sent = hylla_work::address_message(
            &board,
            &others,
            DEVELOPER,
            std::slice::from_ref(name),
            SendTerms::default(),
            lock,
        );
        if offered.contains(name) {
            assert!(sent.is_ok(), "{name} is offered and refused: {sent:?}");
        }
        if name.ends_with("-free") {
            assert!(
                !offered.contains(name) && sent.is_err(),
                "{name}: a lock file there and free is neither offered nor sent to"
            );
        }
    }
    assert_eq!(
        offered,
        names(&[
            "s-held", "s-unread", DEVELOPER, "d-held", "d-none", "d-unread"
        ]),
        "a session with no lock file is sent to but never ran here, so it is not offered"
    );
}
