//! A run's folder after the run: freed at once by a clean end, and held after any other end,
//! across restarts and start-up passes, until released. And the tick that retries a run the
//! start-up pass could not mark Lost.
//!
//! Every time is a fixed value the test builds. Nothing here reads a clock, sleeps or starts a
//! process. Each file test works in its own temporary folder, removed when the test ends.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_runtime::command_run::{
    COMMAND_RUN_PIECE, COMMAND_RUN_RETRY_INTERVAL, COMMAND_RUN_SCHEMA_VERSION, CommandRunAsk,
    CommandRunError, CommandRunListing, CommandRunOutcome, CommandRunOutput, CommandRunOwner,
    CommandRunRecord, CommandRunState, CommandRunStep, CommandRunStore, CommandRunStoreError,
    FOLDER_FREED_NOTE, FileCommandRunStore, FolderHold, FreedWhy, HeldWhy, LostMarkRetry,
    MemoryCommandRunStore, StartUpPass, register_command_runs,
};
use hylla_runtime::core_host::{CoreRegistry, HostCall, TestHost};
use hylla_settings::{DeclaredRun, DeclaredRunRow};
use time::OffsetDateTime;
use uuid::Uuid;

const FOLDER: &str = "/work/a";

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn declared() -> DeclaredRunRow {
    DeclaredRunRow {
        id: "decl-1".to_owned(),
        declaration: DeclaredRun {
            name: "workspace tests".to_owned(),
            argv: vec!["cargo".to_owned(), "test".to_owned()],
            folder_rule: "worktree".to_owned(),
        },
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

const NO_KEYS: &[String] = &[];

fn ask<'a>(declared: &'a DeclaredRunRow, folder: &'a str, hold: bool) -> CommandRunAsk<'a> {
    CommandRunAsk {
        declared,
        folder: Path::new(folder),
        asker: "builder-a",
        card: None,
        timeout: Duration::from_secs(600),
        env_key_names: NO_KEYS,
        hold_until_released: hold,
    }
}

fn file_owner(root: &Path) -> CommandRunOwner<FileCommandRunStore> {
    CommandRunOwner::new(FileCommandRunStore::open(root).expect("the root opens"))
}

/// Who holds a folder, as an ask in it finds.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Folder {
    /// The ask was refused: this run holds the folder, in this state.
    HeldBy(Uuid, CommandRunState),
    /// The ask was refused: the unreadable record at this place names the folder.
    HeldByUnreadable(PathBuf),
    /// The ask was refused, as every ask is: the unreadable record at this place names no folder
    /// that can be read.
    EveryAskRefused(PathBuf),
    /// The ask was taken.
    Free,
}

/// Asks for a run in `folder`. A run that is taken is ended at once as never started, which
/// frees the folder again, so a probe leaves the folder as it found it.
fn probe<S: CommandRunStore>(owner: &CommandRunOwner<S>, folder: &str, now: SystemTime) -> Folder {
    let row = declared();
    match owner.ask(&ask(&row, folder, false), now) {
        Ok(taken) => {
            let ended = owner
                .start_failed(taken.run_id, now)
                .expect("the probe ends");
            assert!(!ended.folder_hold.is_held(), "the probe frees: {ended:?}");
            Folder::Free
        }
        Err(CommandRunError::FolderBusy {
            run_id,
            state,
            folder: busy,
        }) => {
            assert_eq!(busy, PathBuf::from(folder));
            Folder::HeldBy(run_id, state)
        }
        Err(CommandRunError::FolderHeldByUnreadable {
            folder: busy,
            place,
            ..
        }) => {
            assert_eq!(busy, PathBuf::from(folder));
            Folder::HeldByUnreadable(place)
        }
        Err(CommandRunError::UnreadableBlocksEveryAsk { place, .. }) => {
            Folder::EveryAskRefused(place)
        }
        Err(other) => panic!("the probe in {folder} failed: {other:?}"),
    }
}

const OUTPUT: CommandRunOutput = CommandRunOutput {
    bytes: 10,
    bytes_cut: 0,
};

/// The outcome `ended` takes to reach `state`, or `None` for a state no end reaches.
fn outcome(state: CommandRunState) -> Option<CommandRunOutcome> {
    match state {
        CommandRunState::Asked | CommandRunState::Running | CommandRunState::Lost => None,
        CommandRunState::Passed => Some(CommandRunOutcome::Passed),
        CommandRunState::Failed { code } => Some(CommandRunOutcome::Failed { code }),
        CommandRunState::TimedOut => Some(CommandRunOutcome::TimedOut),
        CommandRunState::Stopped => Some(CommandRunOutcome::Stopped),
    }
}

/// How a row's record came to be before the restart.
#[derive(Debug, Clone, Copy)]
enum Made {
    /// Driven through an owner to `state`: asked with the switch, then started and ended, ended
    /// as never started, or marked Lost by a second owner's pass; then released when asked.
    Driven {
        state: CommandRunState,
        never_started: bool,
        switch: bool,
        released: bool,
    },
    /// Written by the code before records stored their hold: no hold and no switch.
    Old(CommandRunState),
    /// A record of a live run in [`FOLDER`] that cannot be read.
    Unreadable(Broken),
}

/// How an unreadable record is broken.
#[derive(Debug, Clone, Copy)]
enum Broken {
    /// A schema version above this code's, every field still there: its folder reads.
    NewerVersion,
    /// Not JSON at all: not even its folder reads.
    NotJson,
}

/// Breaks the record of `run_id` under `root` as `broken` says. Returns its place.
fn break_record(root: &Path, run_id: Uuid, broken: Broken) -> PathBuf {
    let store = FileCommandRunStore::open(root).expect("the root opens");
    let place = store.run_folder(run_id);
    let file = place.join("record.json");
    match broken {
        Broken::NewerVersion => {
            let mut value: serde_json::Value =
                serde_json::from_slice(&fs::read(&file).expect("reads")).expect("JSON");
            value["schema_version"] = serde_json::json!(COMMAND_RUN_SCHEMA_VERSION + 1);
            fs::write(&file, serde_json::to_vec(&value).expect("encodes")).expect("writes");
        }
        Broken::NotJson => fs::write(&file, b"{ not json").expect("breaks"),
    }
    place
}

/// A live run's record in [`FOLDER`] under `root`, broken as `broken` says. Returns its place.
fn write_unreadable(root: &Path, broken: Broken) -> PathBuf {
    let id = write_old(root, CommandRunState::Running);
    break_record(root, id, broken)
}

/// One state a record can be in when a new owner starts over the store, and what follows.
#[derive(Debug, Clone, Copy)]
struct Row {
    made: Made,
    /// Whether the first start-up pass marks it Lost.
    marked: bool,
    /// Whether its folder is held after the pass, and in which state; or free.
    held_in: Option<CommandRunState>,
}

/// The state walked after `state`, or `None` after the last. The match has no wildcard arm, so a
/// new state must be given its place in the walk.
fn after(state: CommandRunState) -> Option<CommandRunState> {
    match state {
        CommandRunState::Asked => Some(CommandRunState::Running),
        CommandRunState::Running => Some(CommandRunState::Passed),
        CommandRunState::Passed => Some(CommandRunState::Failed { code: Some(1) }),
        CommandRunState::Failed { code: Some(_) } => Some(CommandRunState::Failed { code: None }),
        CommandRunState::Failed { code: None } => Some(CommandRunState::TimedOut),
        CommandRunState::TimedOut => Some(CommandRunState::Stopped),
        CommandRunState::Stopped => Some(CommandRunState::Lost),
        CommandRunState::Lost => None,
    }
}

/// Every state a record can be in, from Asked, as [`after`] walks them.
fn states() -> Vec<CommandRunState> {
    std::iter::successors(Some(CommandRunState::Asked), |state| after(*state)).collect()
}

/// Every row of `state`. The match has no wildcard arm, so a new state cannot be added
/// without its rows.
fn rows_for(state: CommandRunState) -> Vec<Row> {
    let driven = |never_started, switch, released| Made::Driven {
        state,
        never_started,
        switch,
        released,
    };
    let row = |made, marked, held_in| Row {
        made,
        marked,
        held_in,
    };
    let held = Some(state);
    match state {
        // A live run becomes Lost, and a Lost run holds its folder, switch or none. A live run
        // cannot be released.
        CommandRunState::Asked | CommandRunState::Running => vec![
            row(
                driven(false, false, false),
                true,
                Some(CommandRunState::Lost),
            ),
            row(
                driven(false, true, false),
                true,
                Some(CommandRunState::Lost),
            ),
            row(Made::Old(state), true, Some(CommandRunState::Lost)),
        ],
        // A clean end frees at once, and a release of it changes nothing; the switch holds until
        // released.
        CommandRunState::Passed | CommandRunState::Failed { code: Some(_) } => vec![
            row(driven(false, false, false), false, None),
            row(driven(false, false, true), false, None),
            row(driven(false, true, false), false, held),
            row(driven(false, true, true), false, None),
            row(Made::Old(state), false, held),
        ],
        // Ended with no code: something may still run, so it holds. Never started: nothing ran,
        // so it frees, unless the switch holds it.
        CommandRunState::Failed { code: None } => vec![
            row(driven(false, false, false), false, held),
            row(driven(false, true, false), false, held),
            row(driven(false, false, true), false, None),
            row(driven(false, true, true), false, None),
            row(driven(true, false, false), false, None),
            row(driven(true, true, false), false, held),
            row(driven(true, true, true), false, None),
            row(Made::Old(state), false, held),
        ],
        // A process of the run may still work in the folder: held until released.
        CommandRunState::TimedOut | CommandRunState::Stopped | CommandRunState::Lost => vec![
            row(driven(false, false, false), false, held),
            row(driven(false, true, false), false, held),
            row(driven(false, false, true), false, None),
            row(driven(false, true, true), false, None),
            row(Made::Old(state), false, held),
        ],
    }
}

/// Drives one run through an owner on `root` to the row's state. Returns its id.
fn drive(root: &Path, state: CommandRunState, never_started: bool, switch: bool) -> Uuid {
    let row = declared();
    let mut owner = file_owner(root);
    let asked = owner
        .ask(&ask(&row, FOLDER, switch), at(10))
        .expect("asked");
    let id = asked.run_id;
    if never_started {
        owner.start_failed(id, at(11)).expect("never started");
        return id;
    }
    if state == CommandRunState::Asked {
        return id;
    }
    owner.started(id, at(11)).expect("started");
    if let Some(outcome) = outcome(state) {
        owner.ended(id, outcome, OUTPUT, at(12)).expect("ended");
    } else if state == CommandRunState::Lost {
        owner = file_owner(root);
        let pass = owner.mark_lost_at_start(at(13)).expect("passes");
        assert_eq!(pass.marked_lost.len(), 1);
    }
    let record = owner.get(id).expect("reads").expect("stored");
    assert_eq!(record.state, state);
    id
}

/// Writes a record as the code before records stored their hold wrote it: schema version 2, no
/// hold and no switch.
fn write_old(root: &Path, state: CommandRunState) -> Uuid {
    let store = FileCommandRunStore::open(root).expect("the root opens");
    let run_id = Uuid::new_v4();
    let record = CommandRunRecord {
        schema_version: 2,
        request_key: None,
        run_id,
        declared_run_id: "decl-1".to_owned(),
        declared_run_name: "workspace tests".to_owned(),
        argv: vec!["cargo".to_owned(), "test".to_owned()],
        folder: PathBuf::from(FOLDER),
        asker: "builder-a".to_owned(),
        card: None,
        timeout_ms: 60_000,
        env_key_names: Vec::new(),
        asked_at_ms: 1_000,
        started_at_ms: (state != CommandRunState::Asked).then_some(2_000),
        ended_at_ms: state.is_final().then_some(3_000),
        state,
        output_path: None,
        output_bytes: 0,
        output_bytes_cut: 0,
        depends_on: None,
        folder_hold: FolderHold::default(),
        hold_until_released: false,
    };
    store.put_new(&record).expect("stored");
    let file = store.run_folder(run_id).join("record.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).expect("reads")).expect("JSON");
    let fields = value.as_object_mut().expect("an object");
    fields.remove("folder_hold");
    fields.remove("hold_until_released");
    fs::write(&file, serde_json::to_vec(&value).expect("encodes")).expect("writes");
    run_id
}

fn make(root: &Path, made: Made) -> Uuid {
    match made {
        Made::Driven {
            state,
            never_started,
            switch,
            released,
        } => {
            let id = drive(root, state, never_started, switch);
            if released {
                let owner = file_owner(root);
                let before = owner.get(id).expect("reads").expect("stored");
                let record = owner.release_folder(id, "orch", at(14)).expect("released");
                if before.folder_hold.is_held() {
                    assert!(matches!(record.folder_hold, FolderHold::Released { .. }));
                } else {
                    assert_eq!(record, before, "a free folder has nothing to release");
                }
            }
            id
        }
        Made::Old(state) => write_old(root, state),
        Made::Unreadable(broken) => {
            let id = write_old(root, CommandRunState::Running);
            break_record(root, id, broken);
            id
        }
    }
}

/// Another folder than [`FOLDER`], which no row's record names.
const OTHER: &str = "/work/other";

/// Makes the row's record, then starts a new owner over the store and walks it: a pass, a second
/// pass, then a restart with a third pass, probing the folder and another after each.
fn walk(row: Row) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let id = make(&root, row.made);
    let place = FileCommandRunStore::open(&root)
        .expect("the root opens")
        .run_folder(id);
    let (expected, other, named) = match (row.made, row.held_in) {
        (Made::Unreadable(Broken::NewerVersion), _) => (
            Folder::HeldByUnreadable(place.clone()),
            Folder::Free,
            Some(PathBuf::from(FOLDER)),
        ),
        (Made::Unreadable(Broken::NotJson), _) => (
            Folder::EveryAskRefused(place.clone()),
            Folder::EveryAskRefused(place.clone()),
            None,
        ),
        (_, Some(state)) => (Folder::HeldBy(id, state), Folder::Free, None),
        (_, None) => (Folder::Free, Folder::Free, None),
    };
    let unreadable = matches!(row.made, Made::Unreadable(_));
    let checks = |owner: &CommandRunOwner<FileCommandRunStore>, now: u64, when: &str| {
        assert_eq!(
            probe(owner, FOLDER, at(now)),
            expected,
            "{row:?}: after {when}"
        );
        assert_eq!(
            probe(owner, OTHER, at(now + 1)),
            other,
            "{row:?}: another folder after {when}"
        );
    };

    let owner = file_owner(&root);
    let first = owner.mark_lost_at_start(at(50)).expect("passes");
    let marked: Vec<Uuid> = first
        .marked_lost
        .iter()
        .map(|record| record.run_id)
        .collect();
    let expected_marked = if row.marked { vec![id] } else { Vec::new() };
    assert_eq!(marked, expected_marked, "{row:?}");
    assert_eq!(first.unreadable.len(), usize::from(unreadable), "{row:?}");
    if unreadable {
        assert_eq!(first.unreadable[0].place, place, "{row:?}");
        assert_eq!(first.unreadable[0].folder, named, "{row:?}");
    }
    checks(&owner, 51, "one pass");

    let second = owner.mark_lost_at_start(at(60)).expect("passes");
    assert!(second.marked_lost.is_empty(), "{row:?}");
    assert_eq!(second.unreadable.len(), usize::from(unreadable), "{row:?}");
    checks(&owner, 61, "a second pass");

    drop(owner);
    let owner = file_owner(&root);
    let third = owner.mark_lost_at_start(at(70)).expect("passes");
    assert!(third.marked_lost.is_empty(), "{row:?}");
    checks(&owner, 71, "a restart");

    // A new owner whose first call is an ask finds the same.
    checks(&file_owner(&root), 81, "a restart with no pass");
}

#[test]
fn every_state_a_record_can_be_in_at_a_restart_walks_as_its_row_says() {
    let states = states();
    assert_eq!(states.len(), 8);
    let mut rows: Vec<Row> = states.into_iter().flat_map(rows_for).collect();
    for broken in [Broken::NewerVersion, Broken::NotJson] {
        rows.push(Row {
            made: Made::Unreadable(broken),
            marked: false,
            held_in: None,
        });
    }
    assert_eq!(rows.len(), 41);
    for row in rows {
        walk(row);
    }
}

#[test]
fn a_lost_runs_folder_survives_a_second_pass_and_a_new_owner() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let id = drive(&root, CommandRunState::Running, false, false);
    let lost = Folder::HeldBy(id, CommandRunState::Lost);

    let owner = file_owner(&root);
    owner.mark_lost_at_start(at(50)).expect("passes");
    owner.mark_lost_at_start(at(60)).expect("passes");
    assert_eq!(probe(&owner, FOLDER, at(61)), lost);

    // A new owner whose first call is an ask, then one that passes twice.
    assert_eq!(probe(&file_owner(&root), FOLDER, at(70)), lost);
    let owner = file_owner(&root);
    owner.mark_lost_at_start(at(80)).expect("passes");
    owner.mark_lost_at_start(at(90)).expect("passes");
    assert_eq!(probe(&owner, FOLDER, at(91)), lost);
    let record = owner.get(id).expect("reads").expect("stored");
    assert_eq!(
        record.folder_hold,
        FolderHold::Held {
            why: HeldWhy::MayStillRun
        }
    );
}

#[tokio::test]
async fn a_held_folder_is_freed_only_by_its_release() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let id = drive(&root, CommandRunState::Lost, false, false);
    let lost = Folder::HeldBy(id, CommandRunState::Lost);

    // A restart, a pass, a second pass, a later ask, the tick, and a long time: none frees it.
    let owner = Arc::new(file_owner(&root));
    let mut registry = CoreRegistry::new();
    register_command_runs(&mut registry, Arc::clone(&owner));
    let mut host = TestHost::new(registry);
    host.start(at(50)).await;
    assert_eq!(probe(&owner, FOLDER, at(51)), lost);
    owner.mark_lost_at_start(at(60)).expect("passes");
    let tick = host.tick(at(1_000_000)).await;
    assert!(tick.notes.is_empty(), "{:?}", tick.notes);
    assert_eq!(probe(&owner, FOLDER, at(1_000_001)), lost);
    assert_eq!(probe(&owner, FOLDER, at(2_000_000)), lost);

    // The release frees it once, and says who and when; the state does not change.
    let released = owner
        .release_folder(id, "orch", at(2_000_010))
        .expect("released");
    assert_eq!(released.state, CommandRunState::Lost);
    assert_eq!(
        released.folder_hold,
        FolderHold::Released {
            was: HeldWhy::MayStillRun,
            by: "orch".to_owned(),
            at_ms: 2_000_010_000,
            note: FOLDER_FREED_NOTE.to_owned(),
        }
    );
    assert_eq!(owner.get(id).expect("reads"), Some(released));
    let row = declared();
    let next = owner
        .ask(&ask(&row, FOLDER, false), at(2_000_020))
        .expect("the next ask is taken");
    owner
        .start_failed(next.run_id, at(2_000_021))
        .expect("ends");

    // The release outlives a restart.
    let owner = file_owner(&root);
    owner.mark_lost_at_start(at(3_000_000)).expect("passes");
    assert_eq!(probe(&owner, FOLDER, at(3_000_001)), Folder::Free);
}

fn run_to_end(
    owner: &CommandRunOwner<FileCommandRunStore>,
    hold: bool,
    outcome: CommandRunOutcome,
) -> CommandRunRecord {
    let row = declared();
    let asked = owner.ask(&ask(&row, FOLDER, hold), at(10)).expect("asked");
    owner.started(asked.run_id, at(11)).expect("started");
    owner
        .ended(asked.run_id, outcome, OUTPUT, at(12))
        .expect("ended")
}

#[test]
fn a_clean_end_frees_the_folder_at_once_and_the_record_says_so() {
    for outcome in [
        CommandRunOutcome::Passed,
        CommandRunOutcome::Failed { code: Some(2) },
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("runs");
        let owner = file_owner(&root);
        let ended = run_to_end(&owner, false, outcome);
        let freed = FolderHold::Freed {
            why: FreedWhy::ExitCode,
            note: FOLDER_FREED_NOTE.to_owned(),
        };
        assert_eq!(ended.folder_hold, freed, "{outcome:?}");
        assert_eq!(owner.get(ended.run_id).expect("reads"), Some(ended));
        assert_eq!(probe(&owner, FOLDER, at(13)), Folder::Free, "{outcome:?}");

        let owner = file_owner(&root);
        owner.mark_lost_at_start(at(20)).expect("passes");
        assert_eq!(probe(&owner, FOLDER, at(21)), Folder::Free, "{outcome:?}");
    }
}

#[test]
fn a_run_whose_process_never_started_frees_its_folder_and_says_why() {
    let owner = CommandRunOwner::new(MemoryCommandRunStore::new());
    let row = declared();
    let asked = owner.ask(&ask(&row, FOLDER, false), at(10)).expect("asked");
    let failed = owner.start_failed(asked.run_id, at(11)).expect("fails");
    assert_eq!(
        failed.folder_hold,
        FolderHold::Freed {
            why: FreedWhy::NeverStarted,
            note: FOLDER_FREED_NOTE.to_owned(),
        }
    );
    assert_eq!(probe(&owner, FOLDER, at(12)), Folder::Free);
}

#[test]
fn with_the_switch_a_clean_end_holds_the_folder_until_released() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let owner = file_owner(&root);
    let ended = run_to_end(&owner, true, CommandRunOutcome::Passed);
    assert!(ended.hold_until_released);
    assert_eq!(
        ended.folder_hold,
        FolderHold::Held {
            why: HeldWhy::UntilReleased
        }
    );
    let held = Folder::HeldBy(ended.run_id, CommandRunState::Passed);
    assert_eq!(probe(&owner, FOLDER, at(13)), held);

    let owner = file_owner(&root);
    owner.mark_lost_at_start(at(20)).expect("passes");
    owner.mark_lost_at_start(at(21)).expect("passes");
    assert_eq!(probe(&owner, FOLDER, at(22)), held);

    let released = owner
        .release_folder(ended.run_id, "a person", at(30))
        .expect("released");
    assert_eq!(
        released.folder_hold,
        FolderHold::Released {
            was: HeldWhy::UntilReleased,
            by: "a person".to_owned(),
            at_ms: 30_000,
            note: FOLDER_FREED_NOTE.to_owned(),
        }
    );
    assert_eq!(probe(&owner, FOLDER, at(31)), Folder::Free);
}

#[test]
fn a_release_is_refused_for_a_live_run_an_unknown_run_and_a_blank_name() {
    let owner = CommandRunOwner::new(MemoryCommandRunStore::new());
    let row = declared();
    let asked = owner.ask(&ask(&row, FOLDER, false), at(10)).expect("asked");
    assert!(matches!(
        owner.release_folder(asked.run_id, "orch", at(11)),
        Err(CommandRunError::StepRefused {
            state: CommandRunState::Asked,
            step: CommandRunStep::ReleaseFolder,
            ..
        })
    ));
    let running = owner.started(asked.run_id, at(12)).expect("started");
    assert!(matches!(
        owner.release_folder(asked.run_id, "orch", at(13)),
        Err(CommandRunError::StepRefused {
            state: CommandRunState::Running,
            step: CommandRunStep::ReleaseFolder,
            ..
        })
    ));
    assert_eq!(owner.get(asked.run_id).expect("reads"), Some(running));
    assert_eq!(
        probe(&owner, FOLDER, at(14)),
        Folder::HeldBy(asked.run_id, CommandRunState::Running)
    );

    let unknown = Uuid::new_v4();
    assert!(matches!(
        owner.release_folder(unknown, "orch", at(15)),
        Err(CommandRunError::NotFound { run_id }) if run_id == unknown
    ));
    for blank in ["", " \t"] {
        assert!(matches!(
            owner.release_folder(asked.run_id, blank, at(16)),
            Err(CommandRunError::ReleaserBlank)
        ));
    }
}

#[test]
fn a_second_release_changes_nothing_and_a_free_folder_has_nothing_to_release() {
    let owner = CommandRunOwner::new(MemoryCommandRunStore::new());
    let row = declared();
    let asked = owner.ask(&ask(&row, FOLDER, false), at(10)).expect("asked");
    owner.started(asked.run_id, at(11)).expect("started");
    owner
        .ended(asked.run_id, CommandRunOutcome::TimedOut, OUTPUT, at(12))
        .expect("ended");

    let first = owner
        .release_folder(asked.run_id, "orch", at(20))
        .expect("released");
    let again = owner
        .release_folder(asked.run_id, "someone else", at(30))
        .expect("a second release is safe");
    assert_eq!(again, first);
    assert_eq!(owner.get(asked.run_id).expect("reads"), Some(first));
    assert_eq!(probe(&owner, "/work/a", at(31)), Folder::Free);

    let clean = owner
        .ask(&ask(&row, "/work/b", false), at(40))
        .expect("asked");
    owner.started(clean.run_id, at(41)).expect("started");
    let passed = owner
        .ended(clean.run_id, CommandRunOutcome::Passed, OUTPUT, at(42))
        .expect("ended");
    assert_eq!(
        owner
            .release_folder(clean.run_id, "orch", at(43))
            .expect("nothing to do"),
        passed
    );
}

#[test]
fn an_old_record_reads_and_holds_its_folder_until_released() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let id = write_old(&root, CommandRunState::Passed);
    let owner = file_owner(&root);
    let record = owner.get(id).expect("an old record reads").expect("stored");
    assert_eq!(record.folder_hold, FolderHold::default());
    assert_eq!(
        record.folder_hold,
        FolderHold::Held {
            why: HeldWhy::NotRecorded
        }
    );
    assert!(!record.hold_until_released);
    assert_eq!(
        probe(&owner, FOLDER, at(10)),
        Folder::HeldBy(id, CommandRunState::Passed)
    );
    owner.release_folder(id, "orch", at(11)).expect("released");
    assert_eq!(probe(&owner, FOLDER, at(12)), Folder::Free);
}

#[test]
fn of_two_held_records_in_one_folder_the_second_holds_once_the_first_is_released() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let first = write_old(&root, CommandRunState::Running);
    let second = write_old(&root, CommandRunState::Running);
    let store = FileCommandRunStore::open(&root).expect("the root opens");
    let mut later = store.get(second).expect("reads").expect("stored");
    later.asked_at_ms = 5_000;
    store.replace(&later).expect("replaced");
    let mut earlier = store.get(first).expect("reads").expect("stored");
    earlier.asked_at_ms = 1_000;
    store.replace(&earlier).expect("replaced");

    let owner = file_owner(&root);
    let pass = owner.mark_lost_at_start(at(50)).expect("passes");
    assert_eq!(pass.marked_lost.len(), 2);
    assert_eq!(
        probe(&owner, FOLDER, at(51)),
        Folder::HeldBy(first, CommandRunState::Lost)
    );
    owner
        .release_folder(first, "orch", at(52))
        .expect("released");
    assert_eq!(
        probe(&owner, FOLDER, at(53)),
        Folder::HeldBy(second, CommandRunState::Lost)
    );
    owner
        .release_folder(second, "orch", at(54))
        .expect("released");
    assert_eq!(probe(&owner, FOLDER, at(55)), Folder::Free);
}

/// A memory store whose replace of one chosen run fails a set number of times, and whose list
/// fails a set number of times, then each succeeds.
struct FailsFirst {
    inner: MemoryCommandRunStore,
    fails: Uuid,
    failures_left: Mutex<u32>,
    list_failures_left: Mutex<u32>,
}

const FAILED_PLACE: &str = "/runs/test-double";

/// Counts one failure down: true while failures were left.
fn fails_now(left: &Mutex<u32>) -> bool {
    let mut left = left.lock().expect("no test thread panicked");
    let fails = *left > 0;
    *left = left.saturating_sub(1);
    fails
}

impl CommandRunStore for FailsFirst {
    fn put_new(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        self.inner.put_new(record)
    }

    fn replace(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        if record.run_id == self.fails && fails_now(&self.failures_left) {
            return Err(CommandRunStoreError::Io {
                place: PathBuf::from(FAILED_PLACE),
                source: io::Error::other("the test double fails this write"),
            });
        }
        self.inner.replace(record)
    }

    fn get(&self, run_id: Uuid) -> Result<Option<CommandRunRecord>, CommandRunStoreError> {
        self.inner.get(run_id)
    }

    fn list(&self) -> Result<CommandRunListing, CommandRunStoreError> {
        if fails_now(&self.list_failures_left) {
            return Err(CommandRunStoreError::Io {
                place: PathBuf::from(FAILED_PLACE),
                source: io::Error::other("the test double fails this list"),
            });
        }
        self.inner.list()
    }

    fn output_path(&self, run_id: Uuid) -> Option<PathBuf> {
        self.inner.output_path(run_id)
    }
}

/// An owner over a store holding one Running run in [`FOLDER`] whose mark fails `failures`
/// times and whose list fails `list_failures` times, its host, and the run's id.
fn failing_mark(
    failures: u32,
    list_failures: u32,
) -> (Arc<CommandRunOwner<FailsFirst>>, TestHost, Uuid) {
    let dir = tempfile::tempdir().expect("tempdir");
    let id = write_old(&dir.path().join("runs"), CommandRunState::Running);
    let record = FileCommandRunStore::open(dir.path().join("runs"))
        .expect("the root opens")
        .get(id)
        .expect("reads")
        .expect("stored");
    let inner = MemoryCommandRunStore::new();
    inner.put_new(&record).expect("stored");
    let owner = Arc::new(CommandRunOwner::new(FailsFirst {
        inner,
        fails: id,
        failures_left: Mutex::new(failures),
        list_failures_left: Mutex::new(list_failures),
    }));
    let mut registry = CoreRegistry::new();
    register_command_runs(&mut registry, Arc::clone(&owner));
    (owner, TestHost::new(registry), id)
}

/// The tick's one result and its note, if any.
fn tick_of(call: HostCall) -> (Option<SystemTime>, Option<(LostMarkRetry, String)>) {
    assert_eq!(call.results.len(), 1);
    let ran = call.results[0].as_ref().expect("the tick succeeds");
    assert_eq!(ran.piece, COMMAND_RUN_PIECE);
    let wake = ran.wake_at;
    let note = call.notes.into_iter().next().map(|noted| {
        assert_eq!(noted.piece, COMMAND_RUN_PIECE);
        let line = noted.note.line().to_owned();
        let retry = noted
            .note
            .downcast::<LostMarkRetry>()
            .expect("the note holds the retry");
        (retry, line)
    });
    (wake, note)
}

#[tokio::test]
async fn the_tick_marks_a_run_the_pass_could_not_and_says_so() {
    let (owner, mut host, id) = failing_mark(1, 0);
    let start = host.start(at(50)).await;
    assert_eq!(
        start.earliest_wake(),
        Some(at(50) + COMMAND_RUN_RETRY_INTERVAL)
    );
    let pass = start.notes[0]
        .note
        .downcast_ref::<StartUpPass>()
        .expect("the pass's note");
    assert_eq!(pass.not_marked.len(), 1);
    assert_eq!(pass.not_marked[0].run_id, id);
    assert_eq!(
        probe(&owner, FOLDER, at(51)),
        Folder::HeldBy(id, CommandRunState::Running)
    );

    let (wake, note) = tick_of(host.tick(at(60)).await);
    assert_eq!(wake, None);
    let (retry, line) = note.expect("the tick says what it marked");
    let marked: Vec<Uuid> = retry
        .marked_lost
        .iter()
        .map(|record| record.run_id)
        .collect();
    assert_eq!(marked, vec![id]);
    assert!(retry.not_marked.is_empty());
    assert_eq!(
        line,
        format!("command runs on tick: 1 marked lost, 0 not marked; marked lost {id}")
    );
    let record = owner.get(id).expect("reads").expect("stored");
    assert_eq!(record.state, CommandRunState::Lost);
    assert_eq!(record.ended_at_ms, Some(60_000));
    assert_eq!(
        record.folder_hold,
        FolderHold::Held {
            why: HeldWhy::MayStillRun
        }
    );
    assert_eq!(
        probe(&owner, FOLDER, at(61)),
        Folder::HeldBy(id, CommandRunState::Lost)
    );

    let (wake, note) = tick_of(host.tick(at(70)).await);
    assert_eq!(wake, None);
    assert!(note.is_none(), "nothing left to try");
}

#[tokio::test]
async fn the_tick_asks_to_wake_while_a_run_is_not_marked_and_not_after() {
    let (owner, mut host, id) = failing_mark(2, 0);
    let start = host.start(at(50)).await;
    assert_eq!(
        start.earliest_wake(),
        Some(at(50) + COMMAND_RUN_RETRY_INTERVAL)
    );

    let (wake, note) = tick_of(host.tick(at(60)).await);
    assert_eq!(wake, Some(at(60) + COMMAND_RUN_RETRY_INTERVAL));
    let (retry, line) = note.expect("the tick says what it could not mark");
    assert!(retry.marked_lost.is_empty());
    assert_eq!(retry.not_marked.len(), 1);
    assert_eq!(retry.not_marked[0].run_id, id);
    assert_eq!(
        line,
        format!(
            "command runs on tick: 0 marked lost, 1 not marked; not marked {id}: \
             {FAILED_PLACE}: the test double fails this write"
        )
    );
    assert_eq!(
        owner.get(id).expect("reads").expect("stored").state,
        CommandRunState::Running
    );
    assert_eq!(
        probe(&owner, FOLDER, at(61)),
        Folder::HeldBy(id, CommandRunState::Running)
    );

    let (wake, note) = tick_of(host.tick(at(120)).await);
    assert_eq!(wake, None);
    let (retry, _) = note.expect("the tick says what it marked");
    assert_eq!(retry.marked_lost.len(), 1);
    assert_eq!(
        probe(&owner, FOLDER, at(121)),
        Folder::HeldBy(id, CommandRunState::Lost)
    );
}

#[tokio::test]
async fn a_start_up_pass_whose_list_failed_is_run_whole_by_the_tick() {
    let (owner, mut host, id) = failing_mark(0, 2);
    let start = host.start(at(50)).await;
    assert_eq!(start.results.len(), 1);
    assert!(start.results[0].is_err(), "the pass's list fails");
    assert!(start.notes.is_empty());

    let (wake, note) = tick_of(host.tick(at(60)).await);
    assert_eq!(wake, Some(at(60) + COMMAND_RUN_RETRY_INTERVAL));
    let (retry, line) = note.expect("the tick says the pass failed again");
    assert!(retry.marked_lost.is_empty());
    assert!(retry.pass_failed.is_some());
    assert_eq!(
        line,
        format!(
            "command runs on tick: 0 marked lost, 0 not marked; start-up pass failed again: \
             {FAILED_PLACE}: the test double fails this list"
        )
    );

    // Until the pass runs, the live run holds its folder and cannot be released.
    assert_eq!(
        probe(&owner, FOLDER, at(61)),
        Folder::HeldBy(id, CommandRunState::Running)
    );
    assert!(matches!(
        owner.release_folder(id, "orch", at(62)),
        Err(CommandRunError::StepRefused {
            state: CommandRunState::Running,
            step: CommandRunStep::ReleaseFolder,
            ..
        })
    ));
    let row = declared();
    let own = owner
        .ask(&ask(&row, "/work/own", false), at(63))
        .expect("asked");

    let (wake, note) = tick_of(host.tick(at(120)).await);
    assert_eq!(wake, None);
    let (retry, line) = note.expect("the tick says what it marked");
    let marked: Vec<Uuid> = retry
        .marked_lost
        .iter()
        .map(|record| record.run_id)
        .collect();
    assert_eq!(marked, vec![id], "a run this owner asked is never marked");
    assert!(retry.pass_failed.is_none());
    assert_eq!(
        line,
        format!("command runs on tick: 1 marked lost, 0 not marked; marked lost {id}")
    );
    assert_eq!(owner.get(own.run_id).expect("reads"), Some(own));
    assert_eq!(
        probe(&owner, FOLDER, at(121)),
        Folder::HeldBy(id, CommandRunState::Lost)
    );

    let (wake, note) = tick_of(host.tick(at(180)).await);
    assert_eq!(wake, None);
    assert!(note.is_none(), "nothing left to try");
}

/// Asks with a key in `folder`: the error, or `None` when the ask was taken (then ended at once
/// as never started, so the folder is as it was).
fn keyed_refusal<S: CommandRunStore>(
    owner: &CommandRunOwner<S>,
    folder: &str,
    now: SystemTime,
) -> Option<CommandRunError> {
    let row = declared();
    match owner.ask_with_key(Uuid::new_v4(), &ask(&row, folder, false), now) {
        Ok(taken) => {
            owner
                .start_failed(taken.run_id, now)
                .expect("the keyed ask ends");
            None
        }
        Err(refused) => Some(refused),
    }
}

/// The reason a record of a version above this code's is named with.
fn newer_version_reason() -> String {
    format!(
        "the record has schema version {}, and this reader knows versions 1 to {}",
        COMMAND_RUN_SCHEMA_VERSION + 1,
        COMMAND_RUN_SCHEMA_VERSION
    )
}

#[tokio::test]
async fn an_unreadable_records_folder_is_held_for_every_ask_there_and_names_the_record() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    // A readable record that holds the folder too, so its release must not free it.
    let old = write_old(&root, CommandRunState::Passed);
    let place = write_unreadable(&root, Broken::NewerVersion);
    let held = Folder::HeldByUnreadable(place.clone());

    let owner = Arc::new(file_owner(&root));
    let refused = owner
        .ask(&ask(&declared(), FOLDER, false), at(10))
        .expect_err("the folder is held");
    let text = refused.to_string();
    assert!(text.contains(&place.display().to_string()), "{text}");
    assert!(text.contains(&newer_version_reason()), "{text}");
    assert!(text.contains(FOLDER), "{text}");
    assert!(matches!(
        keyed_refusal(&owner, FOLDER, at(11)),
        Some(CommandRunError::FolderHeldByUnreadable { place: named, .. }) if named == place
    ));
    // Another folder is free for a keyless ask; a keyed one is still refused, since a key the
    // unreadable record holds cannot be checked.
    assert_eq!(probe(&owner, OTHER, at(12)), Folder::Free);
    assert!(matches!(
        keyed_refusal(&owner, OTHER, at(13)),
        Some(CommandRunError::RequestKeysUncertain)
    ));

    // The start-up pass's note names it on its one line, as before.
    let mut registry = CoreRegistry::new();
    register_command_runs(&mut registry, Arc::clone(&owner));
    let mut host = TestHost::new(registry);
    let start = host.start(at(20)).await;
    let line = start.notes[0].note.line().to_owned();
    assert!(!line.contains('\n'), "{line}");
    assert!(
        line.ends_with(&format!(
            "; unreadable {place:?}: {}",
            newer_version_reason()
        )),
        "{line}"
    );
    assert_eq!(probe(&owner, FOLDER, at(21)), held);
    // A tick, a second pass and the release of the readable record keep it held.
    let tick = host.tick(at(30)).await;
    assert!(tick.notes.is_empty(), "{:?}", tick.notes);
    assert_eq!(probe(&owner, FOLDER, at(31)), held);
    owner.mark_lost_at_start(at(40)).expect("passes");
    assert_eq!(probe(&owner, FOLDER, at(41)), held);
    owner.release_folder(old, "orch", at(42)).expect("released");
    assert_eq!(probe(&owner, FOLDER, at(43)), held);

    // A new owner: at its first ask, and after two passes.
    let owner = file_owner(&root);
    assert_eq!(probe(&owner, FOLDER, at(50)), held);
    owner.mark_lost_at_start(at(51)).expect("passes");
    owner.mark_lost_at_start(at(52)).expect("passes");
    assert_eq!(probe(&owner, FOLDER, at(53)), held);
    assert!(matches!(
        keyed_refusal(&owner, FOLDER, at(54)),
        Some(CommandRunError::FolderHeldByUnreadable { place: named, .. }) if named == place
    ));
    assert_eq!(probe(&owner, OTHER, at(55)), Folder::Free);

    // Setting it aside frees the folder.
    owner
        .release_unreadable(&place, "orch", at(60))
        .expect("set aside");
    assert_eq!(probe(&owner, FOLDER, at(61)), Folder::Free);
    assert_eq!(
        keyed_refusal(&owner, FOLDER, at(62)).map(|e| e.to_string()),
        None
    );
}

#[tokio::test]
async fn a_record_that_is_not_json_refuses_every_ask_until_it_is_set_aside() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let place = write_unreadable(&root, Broken::NotJson);
    let blocked = Folder::EveryAskRefused(place.clone());

    let owner = Arc::new(file_owner(&root));
    for folder in [FOLDER, OTHER] {
        let refused = owner
            .ask(&ask(&declared(), folder, false), at(10))
            .expect_err("every ask is refused");
        let text = refused.to_string();
        assert!(text.contains(&place.display().to_string()), "{text}");
        assert!(text.contains("the record is not JSON"), "{text}");
        assert!(
            text.ends_with("until that record is set aside or reads again"),
            "{text}"
        );
        assert!(matches!(
            keyed_refusal(&owner, folder, at(11)),
            Some(CommandRunError::UnreadableBlocksEveryAsk { place: named, .. }) if named == place
        ));
    }

    // The start-up pass, its tick, a second pass and a restart keep the block.
    let mut registry = CoreRegistry::new();
    register_command_runs(&mut registry, Arc::clone(&owner));
    let mut host = TestHost::new(registry);
    let start = host.start(at(20)).await;
    let line = start.notes[0].note.line().to_owned();
    assert!(!line.contains('\n'), "{line}");
    assert!(
        line.starts_with(&format!(
            "command runs at start: 0 marked lost, 0 not marked, 1 unreadable; unreadable \
             {place:?}: the record is not JSON (line 1, column "
        )),
        "{line}"
    );
    let tick = host.tick(at(30)).await;
    assert!(tick.notes.is_empty(), "{:?}", tick.notes);
    assert_eq!(probe(&owner, OTHER, at(31)), blocked);
    owner.mark_lost_at_start(at(40)).expect("passes");
    assert_eq!(probe(&owner, OTHER, at(41)), blocked);
    let owner = file_owner(&root);
    owner.mark_lost_at_start(at(50)).expect("passes");
    owner.mark_lost_at_start(at(51)).expect("passes");
    assert_eq!(probe(&owner, FOLDER, at(52)), blocked);
    assert_eq!(probe(&owner, OTHER, at(53)), blocked);

    // The way out: once it is set aside, every ask goes on, keyed ones too.
    owner
        .release_unreadable(&place, "a person", at(60))
        .expect("set aside");
    assert_eq!(probe(&owner, FOLDER, at(61)), Folder::Free);
    assert_eq!(probe(&owner, OTHER, at(62)), Folder::Free);
    assert_eq!(
        keyed_refusal(&owner, OTHER, at(63)).map(|e| e.to_string()),
        None
    );
    let owner = file_owner(&root);
    let pass = owner.mark_lost_at_start(at(70)).expect("passes");
    assert!(pass.unreadable.is_empty(), "{pass}");
    assert_eq!(probe(&owner, FOLDER, at(71)), Folder::Free);
}

#[test]
fn a_block_ends_by_itself_once_its_record_reads_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let id = write_old(&root, CommandRunState::Running);
    let file = FileCommandRunStore::open(&root)
        .expect("the root opens")
        .run_folder(id)
        .join("record.json");
    let readable = fs::read(&file).expect("reads");
    let place = break_record(&root, id, Broken::NotJson);

    let owner = file_owner(&root);
    assert_eq!(probe(&owner, OTHER, at(10)), Folder::EveryAskRefused(place));

    // The record reads again in place. No release and no pass follows: the ask reads the store.
    fs::write(&file, readable).expect("mends");
    assert_eq!(probe(&owner, OTHER, at(11)), Folder::Free);
    assert_eq!(
        probe(&owner, FOLDER, at(12)),
        Folder::HeldBy(id, CommandRunState::Running)
    );
}

#[test]
fn setting_aside_keeps_the_bytes_says_who_and_when_and_is_safe_twice() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let place = write_unreadable(&root, Broken::NewerVersion);
    let bytes = fs::read(place.join("record.json")).expect("reads");
    let name = place
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a UTF-8 name")
        .to_owned();

    let owner = file_owner(&root);
    let first = owner
        .release_unreadable(&place, "orch", at(10))
        .expect("set aside");
    let moved_to = root.join(format!(".set-aside-{name}"));
    assert_eq!(first.place, place);
    assert_eq!(first.moved_to, moved_to);
    assert_eq!(first.by, "orch");
    assert_eq!(first.at_ms, 10_000);
    assert!(!place.exists(), "the folder left its place");
    assert_eq!(
        fs::read(moved_to.join("record.json")).expect("the bytes stay"),
        bytes
    );
    let note: serde_json::Value = serde_json::from_slice(
        &fs::read(root.join(format!(".set-aside-{name}.json"))).expect("the note is beside it"),
    )
    .expect("the note is JSON");
    assert_eq!(note["by"], "orch");
    assert_eq!(note["at_ms"], 10_000);
    assert_eq!(note["place"], place.to_str().expect("a UTF-8 place"));

    // A second call writes nothing and returns the first note.
    let again = owner
        .release_unreadable(&place, "someone else", at(20))
        .expect("twice is safe");
    assert_eq!(again, first);
    let store = FileCommandRunStore::open(&root).expect("the root opens");
    let listing = store.list().expect("lists");
    assert!(listing.unreadable.is_empty(), "{:?}", listing.unreadable);
    assert!(listing.records.is_empty(), "{:?}", listing.records);
    assert_eq!(probe(&owner, FOLDER, at(21)), Folder::Free);
}

#[test]
fn only_an_unreadable_run_folder_of_the_store_is_set_aside() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let readable = write_old(&root, CommandRunState::Lost);
    let store = FileCommandRunStore::open(&root).expect("the root opens");
    let owner = file_owner(&root);

    let refused = owner
        .release_unreadable(&store.run_folder(readable), "orch", at(10))
        .expect_err("a readable record is released by its run");
    assert!(
        matches!(
            refused,
            CommandRunError::Store(CommandRunStoreError::SetAsideReadable { run_id, .. })
                if run_id == readable
        ),
        "{refused:?}"
    );
    assert!(store.get(readable).expect("still reads").is_some());
    assert_eq!(
        probe(&owner, FOLDER, at(11)),
        Folder::HeldBy(readable, CommandRunState::Lost)
    );

    for place in [
        root.join(Uuid::new_v4().hyphenated().to_string()),
        dir.path().join("elsewhere"),
        root.clone(),
    ] {
        assert!(
            matches!(
                owner.release_unreadable(&place, "orch", at(12)),
                Err(CommandRunError::Store(
                    CommandRunStoreError::NothingToSetAside { .. }
                ))
            ),
            "{place:?}"
        );
    }
    for blank in ["", " \t"] {
        assert!(matches!(
            owner.release_unreadable(&store.run_folder(readable), blank, at(13)),
            Err(CommandRunError::ReleaserBlank)
        ));
    }
    let memory = CommandRunOwner::new(MemoryCommandRunStore::new());
    assert!(matches!(
        memory.release_unreadable(Path::new("/runs/x"), "orch", at(14)),
        Err(CommandRunError::Store(
            CommandRunStoreError::NothingToSetAside { .. }
        ))
    ));
}

/// A memory store whose replace of one chosen run lands and then reports a failure, a set number
/// of times, as a final sync that fails after the record was written does.
struct LandsThenFails {
    inner: MemoryCommandRunStore,
    fails: Uuid,
    failures_left: Mutex<u32>,
}

impl CommandRunStore for LandsThenFails {
    fn put_new(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        self.inner.put_new(record)
    }

    fn replace(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        self.inner.replace(record)?;
        if record.run_id == self.fails && fails_now(&self.failures_left) {
            return Err(CommandRunStoreError::Io {
                place: PathBuf::from(FAILED_PLACE),
                source: io::Error::other("the test double fails after this write"),
            });
        }
        Ok(())
    }

    fn get(&self, run_id: Uuid) -> Result<Option<CommandRunRecord>, CommandRunStoreError> {
        self.inner.get(run_id)
    }

    fn list(&self) -> Result<CommandRunListing, CommandRunStoreError> {
        self.inner.list()
    }

    fn output_path(&self, run_id: Uuid) -> Option<PathBuf> {
        self.inner.output_path(run_id)
    }
}

#[test]
fn a_release_whose_write_landed_and_then_failed_lets_the_second_record_hold_the_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let first = write_old(&root, CommandRunState::Passed);
    let second = write_old(&root, CommandRunState::Passed);
    let files = FileCommandRunStore::open(&root).expect("the root opens");
    let inner = MemoryCommandRunStore::new();
    for (id, asked_at_ms) in [(first, 1_000), (second, 5_000)] {
        let mut record = files.get(id).expect("reads").expect("stored");
        record.asked_at_ms = asked_at_ms;
        inner.put_new(&record).expect("stored");
    }
    let owner = CommandRunOwner::new(LandsThenFails {
        inner,
        fails: first,
        failures_left: Mutex::new(1),
    });
    assert_eq!(
        probe(&owner, FOLDER, at(10)),
        Folder::HeldBy(first, CommandRunState::Passed)
    );

    assert!(matches!(
        owner.release_folder(first, "orch", at(11)),
        Err(CommandRunError::Store(CommandRunStoreError::Io { .. }))
    ));
    assert_eq!(
        probe(&owner, FOLDER, at(12)),
        Folder::HeldBy(second, CommandRunState::Passed),
        "the failed release already let the second record hold the folder"
    );
    let released = owner
        .release_folder(first, "someone else", at(12))
        .expect("the record already says released");

    assert!(
        matches!(
            &released.folder_hold,
            FolderHold::Released { by, at_ms: 11_000, .. } if by == "orch"
        ),
        "the first release's write stands: {released:?}"
    );
    assert_eq!(
        probe(&owner, FOLDER, at(13)),
        Folder::HeldBy(second, CommandRunState::Passed)
    );
}

/// A release whose write did not land frees nothing: the next ask reads the store again, and the
/// record there still holds the folder.
#[test]
fn a_release_whose_write_did_not_land_leaves_the_folder_held() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let id = write_old(&root, CommandRunState::Passed);
    let record = FileCommandRunStore::open(&root)
        .expect("the root opens")
        .get(id)
        .expect("reads")
        .expect("stored");
    let inner = MemoryCommandRunStore::new();
    inner.put_new(&record).expect("stored");
    let owner = CommandRunOwner::new(FailsFirst {
        inner,
        fails: id,
        failures_left: Mutex::new(1),
        list_failures_left: Mutex::new(0),
    });
    assert_eq!(
        probe(&owner, FOLDER, at(10)),
        Folder::HeldBy(id, CommandRunState::Passed)
    );

    assert!(matches!(
        owner.release_folder(id, "orch", at(11)),
        Err(CommandRunError::Store(CommandRunStoreError::Io { .. }))
    ));

    assert_eq!(
        probe(&owner, FOLDER, at(12)),
        Folder::HeldBy(id, CommandRunState::Passed)
    );
}

#[tokio::test]
async fn the_pass_and_the_tick_say_their_note_lines_are_already_written() {
    let (_owner, mut host, _id) = failing_mark(1, 0);

    let start = host.start(at(50)).await;
    let tick = host.tick(at(60)).await;

    assert_eq!(start.notes.len(), 1);
    assert!(start.notes[0].note.line_is_written());
    assert_eq!(tick.notes.len(), 1);
    assert!(tick.notes[0].note.line_is_written());
}
