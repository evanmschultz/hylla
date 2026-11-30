//! Which board names are held now, as an ended holder's notice reads them, and
//! whom a new message may go to: any name not proven to have ended (a lock
//! file there and free), never decided by a record alone. Real SQLite for the settings; the lock read is a stand-in, so no
//! session or process is started. That a send is stored, delivered or refused
//! is proved where a client writes it, in `hylla-mcp` and `hylla-fe-api`.

use camino::Utf8PathBuf;
use hylla_settings::{
    AgentTypeDeclaration, AgentTypeFreshOrKept, BoardAliases, NewAgentRecord, SettingsDb,
    SettingsError, ShortId, WhenCutOff,
};
use hylla_work::queue_holder::{HolderObservation, HolderUnknown, NameLock};
use hylla_work::{AddressError, DEVELOPER, SendTerms};
use time::OffsetDateTime;

/// Settings with one stored agent type, and that type's id.
async fn settings_with_type() -> (SettingsDb, String) {
    let db = SettingsDb::open_in_memory().await.expect("settings");
    let type_id = with_type(&db).await;
    (db, type_id)
}

/// Stores one agent type in `db`, and returns its id.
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
    let created = db
        .agent_type_upsert(None, &declared.stated())
        .await
        .expect("a stored type");
    created.id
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

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// A lock read that finds every lock free.
fn all_free(_: &[String]) -> HolderObservation {
    HolderObservation::Free
}

/// A send's lock read where every name ran and its lock file is free now.
fn all_ended(_: &[String]) -> NameLock {
    NameLock::Free
}

/// A send's lock read where every name's lock is held.
fn all_running(_: &[String]) -> NameLock {
    NameLock::Held
}

/// A send's lock read where no name has a lock file.
fn no_lock_file(_: &[String]) -> NameLock {
    NameLock::NoLockFile
}

/// Whom a message from `writer` to `picked` goes to, read through `lock`.
fn send<L>(
    board: &hylla_settings::BoardNames,
    writer: &str,
    picked: &[&str],
    lock: L,
) -> Result<Vec<String>, AddressError>
where
    L: Fn(&[String]) -> NameLock,
{
    hylla_work::address_message(
        board,
        &names(&[DEVELOPER]),
        writer,
        &names(picked),
        SendTerms::default(),
        lock,
    )
    .map(|sent| sent.to)
}

#[tokio::test]
async fn names_held_by_a_starting_or_living_record_and_not_after_it_ends() {
    let (db, type_id) = settings_with_type().await;
    let asked = names(&["builder-1"]);
    let id = started(&db, &type_id, "aaaaaa", "builder-1").await;
    assert_eq!(
        hylla_work::names_held(&db, &asked, all_free)
            .await
            .expect("read"),
        asked,
        "a starting agent holds its name"
    );
    db.agent_record_mark_living(&id).await.expect("living");
    assert_eq!(
        hylla_work::names_held(&db, &asked, all_free)
            .await
            .expect("read"),
        asked,
        "a living agent holds its name"
    );
    db.agent_record_mark_ended(&id, at(1_800_000_100))
        .await
        .expect("ended");
    assert!(
        hylla_work::names_held(&db, &asked, all_free)
            .await
            .expect("read")
            .is_empty(),
        "an ended agent holds nothing"
    );
}

#[tokio::test]
async fn names_held_by_a_held_or_unknown_lock_with_no_record() {
    let (db, _) = settings_with_type().await;
    let lock = |session: &[String]| match session[0].as_str() {
        "live" => HolderObservation::Held,
        "unread" => HolderObservation::Unknown(HolderUnknown::UnsupportedPlatform),
        _ => HolderObservation::Free,
    };
    assert_eq!(
        hylla_work::names_held(&db, &names(&["gone", "live", "unread"]), lock)
            .await
            .expect("read"),
        names(&["live", "unread"]),
        "a held lock holds a name, and an unknown one is never read as free"
    );
    assert_eq!(
        hylla_work::names_held(&db, &names(&["gone"]), hylla_work::board_locks(None))
            .await
            .expect("read"),
        names(&["gone"]),
        "with no lock folder every lock is unknown"
    );
}

/// A living agent's record alone decides nothing either way for a message:
/// with its lock file there and free the send is refused, naming every name
/// not running at once; with the lock held it goes; with no lock file it goes
/// with no note, as for a name that never ran. The send reads no records, so
/// the control shows only that the ended holder's read counts the record
/// where the send does not; the client tests prove each client sends through
/// the lock read alone.
#[tokio::test]
async fn names_held_a_living_record_alone_decides_nothing_for_a_message() {
    let (db, type_id) = settings_with_type().await;
    for name in ["planner", "builder-1"] {
        db.board_identity_bind(name, &format!("u-{name}"))
            .await
            .expect("bound");
    }
    let id = started(&db, &type_id, "aaaaaa", "builder-1").await;
    db.agent_record_mark_living(&id).await.expect("living");
    let board = db.board_names().await.expect("names");
    assert_eq!(
        hylla_work::names_held(&db, &names(&["builder-1"]), all_free)
            .await
            .expect("read"),
        names(&["builder-1"]),
        "control: the queue's read counts the record"
    );
    assert_eq!(
        send(&board, DEVELOPER, &["planner", "builder-1"], all_ended),
        Err(AddressError::NotAlive {
            names: names(&["planner", "builder-1"])
        })
    );
    assert_eq!(
        send(&board, DEVELOPER, &["planner", "builder-1"], all_running),
        Ok(names(&["planner", "builder-1"]))
    );
    assert_eq!(
        send(&board, DEVELOPER, &["planner", "builder-1"], no_lock_file),
        Ok(names(&["planner", "builder-1"])),
        "no lock file proves nothing, record or not"
    );
}

/// A session started under an older name still holds that name's lock, and an
/// agent's record may hold an older name: either way the current name is
/// held. The lock read is given every name of the session, the current first.
#[tokio::test]
async fn names_held_under_another_name_of_the_same_session() {
    let (db, type_id) = settings_with_type().await;
    for name in ["builder-new", "reviewer-new"] {
        db.board_identity_bind(name, &format!("u-{name}"))
            .await
            .expect("bound");
    }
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
    let asked = names(&["builder-new", "reviewer-new"]);
    let seen = std::sync::Mutex::new(Vec::new());
    let old_lock_held = |session: &[String]| {
        seen.lock().expect("seen").push(session.to_vec());
        if session.iter().any(|n| n == "builder-old") {
            HolderObservation::Held
        } else {
            HolderObservation::Free
        }
    };
    assert_eq!(
        hylla_work::names_held(&db, &asked, old_lock_held)
            .await
            .expect("read"),
        names(&["builder-new"]),
        "the lock held under the old name holds the current one"
    );
    assert_eq!(
        *seen.lock().expect("seen"),
        [
            names(&["builder-new", "builder-old"]),
            names(&["reviewer-new", "reviewer-old"])
        ]
    );
    started(&db, &type_id, "aaaaaa", "reviewer-old").await;
    assert_eq!(
        hylla_work::names_held(&db, &asked, all_free)
            .await
            .expect("read"),
        names(&["reviewer-new"]),
        "a record under the old name holds the current one"
    );
}

/// A stored agent state this build does not know fails the read with its own
/// error; no name is guessed held or free.
#[tokio::test]
async fn names_held_an_unreadable_record_fails_the_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
    let db = SettingsDb::open(&path).await.expect("settings");
    let type_id = with_type(&db).await;
    started(&db, &type_id, "aaaaaa", "builder-1").await;
    rusqlite::Connection::open(path.as_std_path())
        .expect("a plain connection")
        .execute(
            "UPDATE agent_records SET state = 'paused' WHERE short_id = 'aaaaaa'",
            [],
        )
        .expect("a word written around the store");

    let unknown_state = |err: &SettingsError| matches!(err, SettingsError::UnknownAgentState { short_id } if short_id == "aaaaaa");
    let err = hylla_work::names_held(&db, &names(&["builder-1"]), all_free)
        .await
        .expect_err("an unknown state word fails the read");
    assert!(unknown_state(&err), "{err:?}");
}

/// The person is always there to be sent a message, whatever the locks read.
#[tokio::test]
async fn names_held_the_developer_is_always_running_for_a_message() {
    let (db, _) = settings_with_type().await;
    db.board_identity_bind("builder-1", "u-builder-1")
        .await
        .expect("bound");
    let board = db.board_names().await.expect("names");
    assert_eq!(
        send(&board, "orch", &[DEVELOPER], all_ended),
        Ok(names(&[DEVELOPER]))
    );
    assert_eq!(
        send(&board, "orch", &[DEVELOPER, "builder-1"], all_ended),
        Err(AddressError::NotAlive {
            names: names(&["builder-1"])
        }),
        "only the agent is refused"
    );
}

#[tokio::test]
async fn names_held_a_removed_or_unknown_name_is_refused_as_before() {
    let (db, _) = settings_with_type().await;
    db.board_identity_bind("valv", "u-valv")
        .await
        .expect("bound");
    db.board_identity_remove("valv").await.expect("removed");
    let board = db.board_names().await.expect("names");
    assert_eq!(
        send(&board, DEVELOPER, &["valv", "ghost"], all_ended),
        Err(AddressError::Unknown {
            names: names(&["valv", "ghost"])
        }),
        "unknown comes before not running"
    );
}

/// It fails when a name taken off the board through the core's removal is still offered to
/// the pickers, or a send to it is not refused as unknown by the rule every send takes.
#[tokio::test]
async fn names_held_a_name_taken_off_is_offered_no_more_and_refused_by_address() {
    let (db, _) = settings_with_type().await;
    db.seed_default_board_sessions().await.expect("window");
    db.board_identity_bind("test1", "u-test1")
        .await
        .expect("bound");
    let sessions = tempfile::tempdir().expect("sessions folder");
    let before = hylla_work::names_offered(&db, None).await.expect("offered");
    assert!(
        before.removable.contains(&"test1".to_owned()),
        "a session just bound is in the window"
    );
    let removed = hylla_settings::remove_board_name(&db, sessions.path(), "test1")
        .await
        .expect("taken off");
    assert_eq!(removed.name, "test1");
    let after = hylla_work::names_offered(&db, Some(sessions.path()))
        .await
        .expect("offered");
    assert!(
        !after.offered.contains(&"test1".to_owned()),
        "{:?}",
        after.offered
    );
    assert!(
        !after.removable.contains(&"test1".to_owned()),
        "{:?}",
        after.removable
    );
    let board = db.board_names().await.expect("names");
    assert_eq!(
        send(&board, DEVELOPER, &["test1"], all_ended),
        Err(AddressError::Unknown {
            names: names(&["test1"])
        })
    );
}
