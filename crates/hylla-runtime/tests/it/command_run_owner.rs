//! The command run owner: ask, started, ended, the start-up pass, and reads by anyone.
//!
//! Every time is a fixed value the test builds. Nothing here reads a clock, sleeps or starts a
//! process. Each file test works in its own temporary folder, removed when the test ends.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_runtime::command_run::{
    COMMAND_RUN_PIECE, COMMAND_RUN_SCHEMA_VERSION, COMMAND_RUN_TIMEOUT_CEILING, CommandRunAsk,
    CommandRunError, CommandRunListing, CommandRunOutcome, CommandRunOutput, CommandRunOwner,
    CommandRunRecord, CommandRunState, CommandRunStep, CommandRunStore, CommandRunStoreError,
    FileCommandRunStore, FolderHold, MemoryCommandRunStore, RecordReadError, register_command_runs,
};
use hylla_runtime::core_host::{CoreRegistry, HostCall, TestHost};
use hylla_settings::{DeclaredRun, DeclaredRunRow};
use time::OffsetDateTime;
use uuid::Uuid;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn ms(secs: u64) -> u64 {
    secs * 1_000
}

fn declared(argv: &[&str]) -> DeclaredRunRow {
    DeclaredRunRow {
        id: "decl-1".to_owned(),
        declaration: DeclaredRun {
            name: "workspace tests".to_owned(),
            argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
            folder_rule: "worktree".to_owned(),
        },
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

const NO_KEYS: &[String] = &[];

fn ask<'a>(declared: &'a DeclaredRunRow, folder: &'a str, asker: &'a str) -> CommandRunAsk<'a> {
    CommandRunAsk {
        declared,
        folder: Path::new(folder),
        asker,
        card: None,
        timeout: Duration::from_secs(600),
        env_key_names: NO_KEYS,
        hold_until_released: false,
    }
}

#[test]
fn request_key_recovers_the_current_record_without_repeating_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let owner = file_owner(dir.path());
    let row = declared(&["cargo", "test"]);
    let request = ask(&row, "/work/a", "builder-a");
    let key = Uuid::new_v4();
    let first = owner.ask_with_key(key, &request, at(1)).unwrap();
    assert_eq!(first.request_key, Some(key));
    assert_eq!(owner.ask_with_key(key, &request, at(2)).unwrap(), first);
    let running = owner.started(first.run_id, at(3)).unwrap();
    assert_eq!(owner.ask_with_key(key, &request, at(4)).unwrap(), running);
    drop(owner);
    let owner = file_owner(dir.path());
    let lost = owner
        .mark_lost_at_start(at(5))
        .unwrap()
        .marked_lost
        .pop()
        .unwrap();
    assert_eq!(lost.state, CommandRunState::Lost);
    let changed = declared(&["cargo", "check"]);
    assert!(matches!(
        owner.ask_with_key(key, &ask(&changed, "/work/a", "builder-a"), at(6)),
        Err(CommandRunError::RequestKeyConflict)
    ));
    assert_eq!(owner.ask_with_key(key, &request, at(7)).unwrap(), lost);
    assert_eq!(owner.store().list().unwrap().records.len(), 1);
}

const OUTPUT: CommandRunOutput = CommandRunOutput {
    bytes: 4_096,
    bytes_cut: 12,
};

/// Asks, starts and ends one run.
fn run_to_end<S: CommandRunStore>(
    owner: &CommandRunOwner<S>,
    ask: &CommandRunAsk<'_>,
    outcome: CommandRunOutcome,
) -> CommandRunRecord {
    let asked = owner.ask(ask, at(10)).expect("asked");
    owner.started(asked.run_id, at(11)).expect("started");
    owner
        .ended(asked.run_id, outcome, OUTPUT, at(20))
        .expect("ended")
}

fn file_owner(root: &Path) -> Arc<CommandRunOwner<FileCommandRunStore>> {
    Arc::new(CommandRunOwner::new(
        FileCommandRunStore::open(root).expect("the root opens"),
    ))
}

/// A host over the owner's start-up pass and its tick.
fn host_over<S: CommandRunStore + 'static>(owner: &Arc<CommandRunOwner<S>>) -> TestHost {
    let mut registry = CoreRegistry::new();
    register_command_runs(&mut registry, Arc::clone(owner));
    TestHost::new(registry)
}

fn assert_the_pass_ran(call: &HostCall) {
    assert_eq!(call.results.len(), 1);
    let ran = call.results[0]
        .as_ref()
        .expect("the start-up pass succeeds");
    assert_eq!(ran.piece, COMMAND_RUN_PIECE);
    assert_eq!(ran.wake_at, None);
}

fn stored(state: CommandRunState, folder: &str) -> CommandRunRecord {
    CommandRunRecord {
        schema_version: COMMAND_RUN_SCHEMA_VERSION,
        request_key: None,
        run_id: Uuid::new_v4(),
        declared_run_id: "decl-1".to_owned(),
        declared_run_name: "workspace tests".to_owned(),
        argv: vec!["cargo".to_owned(), "test".to_owned()],
        folder: PathBuf::from(folder),
        asker: "builder-a".to_owned(),
        card: None,
        timeout_ms: 60_000,
        env_key_names: Vec::new(),
        asked_at_ms: ms(1),
        started_at_ms: (state != CommandRunState::Asked).then_some(ms(2)),
        ended_at_ms: state.is_final().then_some(ms(3)),
        state,
        output_path: None,
        output_bytes: 0,
        output_bytes_cut: 0,
        depends_on: None,
        folder_hold: FolderHold::for_state(state, false),
        hold_until_released: false,
    }
}

#[tokio::test]
async fn a_passed_and_a_failed_run_are_read_by_a_second_reader_and_kept_across_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let row = declared(&["cargo", "nextest", "run"]);

    let owner = file_owner(&root);
    let mut host = host_over(&owner);
    assert_the_pass_ran(&host.start(at(1)).await);
    let passed = run_to_end(
        &owner,
        &ask(&row, "/work/a", "builder-a"),
        CommandRunOutcome::Passed,
    );
    let failed = run_to_end(
        &owner,
        &ask(&row, "/work/b", "builder-a"),
        CommandRunOutcome::Failed { code: Some(101) },
    );

    assert_eq!(passed.state, CommandRunState::Passed);
    assert_eq!(passed.asker, "builder-a");
    assert_eq!(passed.ended_at_ms, Some(ms(20)));
    assert_eq!((passed.output_bytes, passed.output_bytes_cut), (4_096, 12));
    assert_eq!(failed.state, CommandRunState::Failed { code: Some(101) });

    // A second reader, who did not ask, reads both through the owner and through its own store.
    let second_reader = FileCommandRunStore::open(&root).expect("the root opens");
    for kept in [&passed, &failed] {
        assert_eq!(owner.get(kept.run_id).expect("reads"), Some(kept.clone()));
        assert_eq!(
            second_reader.get(kept.run_id).expect("reads"),
            Some(kept.clone())
        );
    }

    // A restart: a new owner on a new store on the same root, and a new host start.
    drop(host);
    drop(owner);
    let restarted = file_owner(&root);
    let mut host = host_over(&restarted);
    assert_the_pass_ran(&host.start(at(100)).await);

    for kept in [&passed, &failed] {
        assert_eq!(
            restarted.get(kept.run_id).expect("reads"),
            Some(kept.clone())
        );
    }
}

#[test]
fn a_second_ask_in_the_same_folder_is_refused_until_the_first_ends() {
    let owner = CommandRunOwner::new(MemoryCommandRunStore::new());
    let row = declared(&["cargo", "test"]);
    let first = owner
        .ask(&ask(&row, "/work/a", "builder-a"), at(10))
        .expect("asked");

    // The same folder, written with a trailing separator, a `.` part and a repeated separator.
    for spelling in ["/work/a", "/work/a/", "/work/./a", "/work//a"] {
        let refused = owner
            .ask(&ask(&row, spelling, "builder-b"), at(11))
            .expect_err("the folder is held");
        assert!(
            matches!(refused, CommandRunError::FolderBusy { run_id, .. } if run_id == first.run_id),
            "{spelling}: {refused:?}"
        );
    }
    owner
        .ask(&ask(&row, "/work/b", "builder-b"), at(11))
        .expect("another folder is free");

    owner.started(first.run_id, at(12)).expect("started");
    let refused = owner
        .ask(&ask(&row, "/work/a", "builder-b"), at(13))
        .expect_err("a running run holds the folder too");
    assert!(
        matches!(refused, CommandRunError::FolderBusy { run_id, .. } if run_id == first.run_id)
    );

    owner
        .ended(
            first.run_id,
            CommandRunOutcome::Passed,
            CommandRunOutput::default(),
            at(14),
        )
        .expect("ended");
    let next = owner
        .ask(&ask(&row, "/work/a", "builder-b"), at(15))
        .expect("the folder is free again");
    assert_ne!(next.run_id, first.run_id);
    assert_eq!(next.state, CommandRunState::Asked);
}

#[test]
fn a_live_run_already_stored_holds_its_folder_through_the_start_up_pass() {
    let store = Arc::new(MemoryCommandRunStore::new());
    let left_running = stored(CommandRunState::Running, "/work/a");
    store.put_new(&left_running).expect("stored");
    let owner = CommandRunOwner::new(Arc::clone(&store));
    let row = declared(&["cargo", "test"]);

    let refused = owner
        .ask(&ask(&row, "/work/a", "builder-b"), at(10))
        .expect_err("the stored running run holds the folder");
    assert!(
        matches!(refused, CommandRunError::FolderBusy { run_id, .. } if run_id == left_running.run_id)
    );
    owner
        .ask(&ask(&row, "/work/b", "builder-b"), at(10))
        .expect("another folder is free");

    let pass = owner.mark_lost_at_start(at(11)).expect("passes");
    assert_eq!(pass.marked_lost.len(), 1);
    assert_eq!(pass.marked_lost[0].run_id, left_running.run_id);

    // A Lost run's process may still work in the folder, so the folder stays held.
    assert!(matches!(
        owner.ask(&ask(&row, "/work/a", "builder-b"), at(12)),
        Err(CommandRunError::FolderBusy { run_id, state: CommandRunState::Lost, .. })
            if run_id == left_running.run_id
    ));
}

#[test]
fn an_ask_keeps_the_declared_argv_and_only_key_names() {
    let store = Arc::new(MemoryCommandRunStore::new());
    let owner = CommandRunOwner::new(Arc::clone(&store));
    let row = declared(&["cargo", "test", "--", "a name with spaces"]);
    let keys = vec!["CARGO_TARGET_DIR".to_owned(), "RUST_LOG".to_owned()];
    let request = CommandRunAsk {
        card: Some("card-key"),
        env_key_names: &keys,
        ..ask(&row, "/work/a", "builder-a")
    };

    let asked = owner.ask(&request, at(10)).expect("asked");

    assert_eq!(asked.argv, row.declaration.argv);
    assert_eq!(asked.argv.len(), 4);
    assert_eq!(asked.declared_run_id, "decl-1");
    assert_eq!(asked.declared_run_name, "workspace tests");
    assert_eq!(asked.folder, PathBuf::from("/work/a"));
    assert_eq!(asked.card.as_deref(), Some("card-key"));
    assert_eq!(asked.env_key_names, keys);
    assert_eq!(asked.timeout_ms, 600_000);
    assert_eq!(asked.asked_at_ms, ms(10));
    assert_eq!((asked.started_at_ms, asked.ended_at_ms), (None, None));
    assert_eq!(asked.depends_on, None);
    assert_eq!(store.get(asked.run_id).expect("reads"), Some(asked));
}

#[test]
fn the_file_owner_names_an_output_place_in_the_runs_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let owner = file_owner(&dir.path().join("runs"));
    let row = declared(&["cargo", "test"]);

    let asked = owner
        .ask(&ask(&row, "/work/a", "builder-a"), at(10))
        .expect("asked");

    assert_eq!(
        asked.output_path,
        Some(owner.store().run_folder(asked.run_id).join("output.log"))
    );
}

#[test]
fn each_bad_ask_is_refused_and_stores_nothing() {
    let store = Arc::new(MemoryCommandRunStore::new());
    let owner = CommandRunOwner::new(Arc::clone(&store));
    let row = declared(&["cargo", "test"]);
    let with_value = vec!["GOOD".to_owned(), "TOKEN=secret".to_owned()];

    let refused = owner
        .ask(&ask(&row, "work/a", "builder-a"), at(10))
        .expect_err("relative");
    assert!(matches!(refused, CommandRunError::FolderNotAbsolute { .. }));

    for blank in ["", " ", "\t\n "] {
        assert!(
            matches!(
                owner.ask(&ask(&row, "/work/a", blank), at(10)),
                Err(CommandRunError::AskerBlank)
            ),
            "{blank:?}"
        );
    }

    let zero = CommandRunAsk {
        timeout: Duration::ZERO,
        ..ask(&row, "/work/a", "builder-a")
    };
    assert!(matches!(
        owner.ask(&zero, at(10)),
        Err(CommandRunError::TimeoutZero)
    ));

    let over = CommandRunAsk {
        timeout: COMMAND_RUN_TIMEOUT_CEILING + Duration::from_millis(1),
        ..ask(&row, "/work/a", "builder-a")
    };
    assert!(matches!(
        owner.ask(&over, at(10)),
        Err(CommandRunError::TimeoutOverCeiling { .. })
    ));

    let leaked = CommandRunAsk {
        env_key_names: &with_value,
        ..ask(&row, "/work/a", "builder-a")
    };
    let refused = owner.ask(&leaked, at(10)).expect_err("a value is refused");
    assert!(matches!(
        refused,
        CommandRunError::EnvKeyNameInvalid { index: 1, .. }
    ));
    assert!(!refused.to_string().contains("secret"));

    // A pasted token holds no `=`, but it is one long run with no word breaks.
    let token = "SKANTAPI03XQ7RT2LMNOPVW8K".to_owned();
    let pasted = vec![token.clone()];
    let pasted_ask = CommandRunAsk {
        env_key_names: &pasted,
        ..ask(&row, "/work/a", "builder-a")
    };
    let refused = owner
        .ask(&pasted_ask, at(10))
        .expect_err("a pasted token is refused");
    assert!(matches!(
        refused,
        CommandRunError::EnvKeyNameInvalid { index: 0, .. }
    ));
    assert!(!refused.to_string().contains(&token));

    assert!(store.list().expect("lists").records.is_empty());

    let at_ceiling = CommandRunAsk {
        timeout: COMMAND_RUN_TIMEOUT_CEILING,
        ..ask(&row, "/work/a", "builder-a")
    };
    owner
        .ask(&at_ceiling, at(10))
        .expect("the ceiling itself is allowed");
}

#[test]
fn each_step_out_of_order_is_refused_and_changes_nothing() {
    let store = Arc::new(MemoryCommandRunStore::new());
    let owner = CommandRunOwner::new(Arc::clone(&store));
    let row = declared(&["cargo", "test"]);
    let asked = owner
        .ask(&ask(&row, "/work/a", "builder-a"), at(10))
        .expect("asked");

    let refused = owner
        .ended(asked.run_id, CommandRunOutcome::Passed, OUTPUT, at(11))
        .expect_err("an asked run has not started");
    assert!(matches!(
        refused,
        CommandRunError::StepRefused {
            state: CommandRunState::Asked,
            step: CommandRunStep::End,
            ..
        }
    ));
    assert_eq!(store.get(asked.run_id).expect("reads"), Some(asked.clone()));

    let running = owner.started(asked.run_id, at(12)).expect("started");
    let refused = owner
        .started(asked.run_id, at(13))
        .expect_err("a running run does not start again");
    assert!(matches!(
        refused,
        CommandRunError::StepRefused {
            state: CommandRunState::Running,
            step: CommandRunStep::Start,
            ..
        }
    ));
    assert_eq!(store.get(asked.run_id).expect("reads"), Some(running));

    let unknown = Uuid::new_v4();
    assert!(matches!(
        owner.started(unknown, at(13)),
        Err(CommandRunError::NotFound { run_id }) if run_id == unknown
    ));
    assert!(matches!(
        owner.ended(unknown, CommandRunOutcome::Passed, OUTPUT, at(13)),
        Err(CommandRunError::NotFound { run_id }) if run_id == unknown
    ));
}

#[test]
fn a_final_state_never_changes() {
    let store = Arc::new(MemoryCommandRunStore::new());
    let owner = CommandRunOwner::new(Arc::clone(&store));
    let row = declared(&["cargo", "test"]);
    let outcomes = [
        CommandRunOutcome::Passed,
        CommandRunOutcome::Failed { code: Some(1) },
        CommandRunOutcome::Failed { code: None },
        CommandRunOutcome::TimedOut,
        CommandRunOutcome::Stopped,
    ];

    for (n, outcome) in outcomes.into_iter().enumerate() {
        let folder = format!("/work/{n}");
        let ended = run_to_end(&owner, &ask(&row, &folder, "builder-a"), outcome);
        assert!(ended.state.is_final());

        assert!(matches!(
            owner.started(ended.run_id, at(30)),
            Err(CommandRunError::StepRefused {
                step: CommandRunStep::Start,
                ..
            })
        ));
        assert!(matches!(
            owner.ended(ended.run_id, CommandRunOutcome::Passed, OUTPUT, at(30)),
            Err(CommandRunError::StepRefused {
                step: CommandRunStep::End,
                ..
            })
        ));
        assert!(matches!(
            owner.start_failed(ended.run_id, at(30)),
            Err(CommandRunError::StepRefused {
                step: CommandRunStep::StartFailed,
                ..
            })
        ));
        assert_eq!(store.get(ended.run_id).expect("reads"), Some(ended));
    }
}

#[test]
fn a_run_whose_process_never_started_fails_with_no_code_and_frees_its_folder() {
    let store = Arc::new(MemoryCommandRunStore::new());
    let owner = CommandRunOwner::new(Arc::clone(&store));
    let row = declared(&["cargo", "test"]);
    let asked = owner
        .ask(&ask(&row, "/work/a", "builder-a"), at(10))
        .expect("asked");

    let failed = owner
        .start_failed(asked.run_id, at(11))
        .expect("the start failed");

    assert_eq!(failed.state, CommandRunState::Failed { code: None });
    assert_eq!(failed.started_at_ms, None);
    assert_eq!(failed.ended_at_ms, Some(ms(11)));
    assert_eq!(store.get(asked.run_id).expect("reads"), Some(failed));
    let next = owner
        .ask(&ask(&row, "/work/a", "builder-b"), at(12))
        .expect("the folder is free again");
    assert_ne!(next.run_id, asked.run_id);

    let unknown = Uuid::new_v4();
    assert!(matches!(
        owner.start_failed(unknown, at(13)),
        Err(CommandRunError::NotFound { run_id }) if run_id == unknown
    ));
}

#[test]
fn a_failed_start_is_refused_from_running_and_changes_nothing() {
    let store = Arc::new(MemoryCommandRunStore::new());
    let owner = CommandRunOwner::new(Arc::clone(&store));
    let row = declared(&["cargo", "test"]);
    let asked = owner
        .ask(&ask(&row, "/work/a", "builder-a"), at(10))
        .expect("asked");
    let running = owner.started(asked.run_id, at(11)).expect("started");

    let refused = owner
        .start_failed(asked.run_id, at(12))
        .expect_err("a running run has started");

    assert!(matches!(
        refused,
        CommandRunError::StepRefused {
            state: CommandRunState::Running,
            step: CommandRunStep::StartFailed,
            ..
        }
    ));
    assert_eq!(store.get(asked.run_id).expect("reads"), Some(running));
    assert!(matches!(
        owner.ask(&ask(&row, "/work/a", "builder-b"), at(13)),
        Err(CommandRunError::FolderBusy { run_id, .. }) if run_id == asked.run_id
    ));
}

#[tokio::test]
async fn the_start_up_pass_marks_asked_and_running_lost_and_leaves_final_runs() {
    let store = Arc::new(MemoryCommandRunStore::new());
    let asked = stored(CommandRunState::Asked, "/work/a");
    let running = stored(CommandRunState::Running, "/work/b");
    let finals = [
        stored(CommandRunState::Passed, "/work/c"),
        stored(CommandRunState::Failed { code: None }, "/work/d"),
        stored(CommandRunState::TimedOut, "/work/e"),
        stored(CommandRunState::Stopped, "/work/f"),
        stored(CommandRunState::Lost, "/work/g"),
    ];
    for record in [&asked, &running].into_iter().chain(&finals) {
        store.put_new(record).expect("stored");
    }

    let owner = Arc::new(CommandRunOwner::new(Arc::clone(&store)));
    let mut host = host_over(&owner);
    assert_the_pass_ran(&host.start(at(50)).await);

    for was_live in [&asked, &running] {
        let now = store.get(was_live.run_id).expect("reads").expect("kept");
        assert_eq!(now.state, CommandRunState::Lost);
        assert_eq!(now.ended_at_ms, Some(ms(50)));
        assert_eq!(now.started_at_ms, was_live.started_at_ms);
    }
    for kept in &finals {
        assert_eq!(store.get(kept.run_id).expect("reads"), Some(kept.clone()));
    }
    let after_first = store.list().expect("lists").records;

    // The same host does not start twice.
    assert!(host.start(at(60)).await.results.is_empty());
    // A new host and owner on the same store: the pass runs again and marks nothing.
    let again = Arc::new(CommandRunOwner::new(Arc::clone(&store)));
    let mut host = host_over(&again);
    assert_the_pass_ran(&host.start(at(70)).await);
    assert!(
        again
            .mark_lost_at_start(at(80))
            .expect("passes")
            .marked_lost
            .is_empty()
    );

    assert_eq!(store.list().expect("lists").records, after_first);
}

#[test]
fn the_start_up_pass_leaves_a_run_its_own_owner_asked() {
    let owner = CommandRunOwner::new(MemoryCommandRunStore::new());
    let row = declared(&["cargo", "test"]);
    let asked = owner
        .ask(&ask(&row, "/work/a", "builder-a"), at(10))
        .expect("asked");

    let pass = owner.mark_lost_at_start(at(11)).expect("passes");

    assert!(pass.marked_lost.is_empty());
    let now = owner.get(asked.run_id).expect("reads").expect("kept");
    assert_eq!(now.state, CommandRunState::Asked);
}

#[tokio::test]
async fn the_start_up_pass_goes_on_past_a_broken_record() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("runs");
    let store = FileCommandRunStore::open(&root).expect("the root opens");
    let broken = stored(CommandRunState::Running, "/work/a");
    let live = stored(CommandRunState::Running, "/work/b");
    store.put_new(&broken).expect("stored");
    store.put_new(&live).expect("stored");
    let broken_file = store.run_folder(broken.run_id).join("record.json");
    fs::write(&broken_file, b"{ not json").expect("overwrite");

    let owner = file_owner(&root);
    let mut host = host_over(&owner);
    assert_the_pass_ran(&host.start(at(50)).await);

    let now = owner.get(live.run_id).expect("reads").expect("kept");
    assert_eq!(now.state, CommandRunState::Lost);
    assert_eq!(fs::read(broken_file).expect("reads"), b"{ not json");
    assert!(matches!(
        owner.get(broken.run_id),
        Err(CommandRunError::Store(CommandRunStoreError::Unreadable { run_id, .. }))
            if run_id == broken.run_id
    ));

    let pass = owner
        .mark_lost_at_start(at(60))
        .expect("a broken record does not stop it");
    assert!(pass.marked_lost.is_empty());
    assert_eq!(pass.unreadable.len(), 1);
    assert_eq!(pass.unreadable[0].place, store.run_folder(broken.run_id));
    assert!(matches!(
        pass.unreadable[0].reason,
        RecordReadError::NotJson { .. }
    ));
}

/// A memory store whose replace of one chosen run always fails, as a full disk would.
struct FailsOneReplace {
    inner: MemoryCommandRunStore,
    fails: Uuid,
}

impl CommandRunStore for FailsOneReplace {
    fn put_new(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        self.inner.put_new(record)
    }

    fn replace(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        if record.run_id == self.fails {
            return Err(CommandRunStoreError::Io {
                place: PathBuf::from("/runs/test-double"),
                source: io::Error::other("the test double fails this write"),
            });
        }
        self.inner.replace(record)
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
fn the_start_up_pass_goes_on_past_a_failed_write_and_names_the_run() {
    let fails = stored(CommandRunState::Running, "/work/a");
    let live = stored(CommandRunState::Asked, "/work/b");
    let inner = MemoryCommandRunStore::new();
    inner.put_new(&fails).expect("stored");
    inner.put_new(&live).expect("stored");
    let owner = CommandRunOwner::new(FailsOneReplace {
        inner,
        fails: fails.run_id,
    });
    let row = declared(&["cargo", "test"]);

    let pass = owner
        .mark_lost_at_start(at(50))
        .expect("a failed write does not fail the pass");

    assert_eq!(pass.marked_lost.len(), 1);
    assert_eq!(pass.marked_lost[0].run_id, live.run_id);
    assert_eq!(pass.not_marked.len(), 1);
    assert_eq!(pass.not_marked[0].run_id, fails.run_id);
    assert!(matches!(
        pass.not_marked[0].reason,
        CommandRunStoreError::Io { .. }
    ));
    assert!(pass.unreadable.is_empty());

    let now = owner.get(live.run_id).expect("reads").expect("kept");
    assert_eq!(now.state, CommandRunState::Lost);
    assert_eq!(now.ended_at_ms, Some(ms(50)));
    assert_eq!(owner.get(fails.run_id).expect("reads"), Some(fails.clone()));

    // The run not marked still holds its folder, and so does the run marked Lost.
    assert!(matches!(
        owner.ask(&ask(&row, "/work/a", "builder-b"), at(51)),
        Err(CommandRunError::FolderBusy { run_id, .. }) if run_id == fails.run_id
    ));
    assert!(matches!(
        owner.ask(&ask(&row, "/work/b", "builder-b"), at(51)),
        Err(CommandRunError::FolderBusy { run_id, state: CommandRunState::Lost, .. })
            if run_id == live.run_id
    ));
}
