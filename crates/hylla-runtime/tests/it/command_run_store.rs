//! The command run stores, in memory and on files, through their trait.
//!
//! Every time is a fixed number the test builds. Nothing here reads a clock, sleeps or starts a
//! process. Each file test works in its own temporary folder, removed when the test ends.

use std::fs;
use std::path::{Path, PathBuf};

use hylla_runtime::command_run::{
    COMMAND_RUN_SCHEMA_VERSION, CommandRunRecord, CommandRunState, CommandRunStore,
    CommandRunStoreError, FileCommandRunStore, FolderHold, MemoryCommandRunStore, RecordReadError,
};
use uuid::Uuid;

fn record(state: CommandRunState, asked_at_ms: u64) -> CommandRunRecord {
    CommandRunRecord {
        schema_version: COMMAND_RUN_SCHEMA_VERSION,
        request_key: None,
        run_id: Uuid::new_v4(),
        declared_run_id: "decl-1".to_owned(),
        declared_run_name: "workspace tests".to_owned(),
        argv: vec!["cargo".to_owned(), "test".to_owned()],
        folder: PathBuf::from("/work/tree"),
        asker: "builder-a".to_owned(),
        card: Some("card-key".to_owned()),
        timeout_ms: 60_000,
        env_key_names: vec!["CARGO_TARGET_DIR".to_owned()],
        asked_at_ms,
        started_at_ms: None,
        ended_at_ms: None,
        state,
        output_path: None,
        output_bytes: 0,
        output_bytes_cut: 0,
        depends_on: None,
        folder_hold: FolderHold::for_state(state, false),
        hold_until_released: false,
    }
}

fn file_store(dir: &tempfile::TempDir) -> FileCommandRunStore {
    FileCommandRunStore::open(dir.path().join("runs")).expect("the root opens")
}

/// The same checks for both stores: they must behave alike behind the trait.
fn keeps_puts_replaces_and_lists(store: &dyn CommandRunStore) {
    let first = record(CommandRunState::Asked, 2_000);
    let second = record(CommandRunState::Passed, 1_000);
    store.put_new(&first).expect("a new run is stored");
    store.put_new(&second).expect("a second run is stored");

    assert_eq!(store.get(first.run_id).expect("reads"), Some(first.clone()));
    assert_eq!(store.get(Uuid::new_v4()).expect("reads"), None);

    let running = CommandRunRecord {
        state: CommandRunState::Running,
        started_at_ms: Some(3_000),
        ..first.clone()
    };
    store.replace(&running).expect("a stored run is replaced");
    assert_eq!(
        store.get(first.run_id).expect("reads"),
        Some(running.clone())
    );

    let listing = store.list().expect("the store lists");
    assert!(listing.unreadable.is_empty());
    // Oldest asked first.
    assert_eq!(listing.records, vec![second, running]);
}

fn refuses_a_second_put_and_a_replace_of_nothing(store: &dyn CommandRunStore) {
    let first = record(CommandRunState::Asked, 1_000);
    store.put_new(&first).expect("a new run is stored");

    let again = CommandRunRecord {
        asker: "someone else".to_owned(),
        ..first.clone()
    };
    let refused = store.put_new(&again).expect_err("the id is taken");
    assert!(matches!(
        refused,
        CommandRunStoreError::AlreadyStored { run_id } if run_id == first.run_id
    ));
    assert_eq!(store.get(first.run_id).expect("reads"), Some(first));

    let unknown = record(CommandRunState::Asked, 1_000);
    let refused = store.replace(&unknown).expect_err("nothing to replace");
    assert!(matches!(
        refused,
        CommandRunStoreError::NotStored { run_id } if run_id == unknown.run_id
    ));
    assert_eq!(store.get(unknown.run_id).expect("reads"), None);
}

#[test]
fn the_memory_store_keeps_puts_replaces_and_lists() {
    keeps_puts_replaces_and_lists(&MemoryCommandRunStore::new());
}

#[test]
fn the_file_store_keeps_puts_replaces_and_lists() {
    let dir = tempfile::tempdir().expect("tempdir");
    keeps_puts_replaces_and_lists(&file_store(&dir));
}

#[test]
fn the_memory_store_refuses_a_second_put_and_a_replace_of_nothing() {
    refuses_a_second_put_and_a_replace_of_nothing(&MemoryCommandRunStore::new());
}

#[test]
fn the_file_store_refuses_a_second_put_and_a_replace_of_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    refuses_a_second_put_and_a_replace_of_nothing(&file_store(&dir));
}

#[test]
fn a_new_file_store_on_the_same_root_reads_what_was_kept() {
    let dir = tempfile::tempdir().expect("tempdir");
    let kept = CommandRunRecord {
        state: CommandRunState::Failed { code: Some(101) },
        ended_at_ms: Some(9_000),
        ..record(CommandRunState::Asked, 1_000)
    };
    file_store(&dir).put_new(&kept).expect("stored");

    let reopened = file_store(&dir);

    assert_eq!(
        reopened.get(kept.run_id).expect("reads"),
        Some(kept.clone())
    );
    assert_eq!(reopened.list().expect("lists").records, vec![kept]);
}

#[test]
fn a_run_folder_holds_only_the_whole_record_after_a_replace() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let first = record(CommandRunState::Asked, 1_000);
    store.put_new(&first).expect("stored");
    store
        .replace(&CommandRunRecord {
            state: CommandRunState::Running,
            ..first.clone()
        })
        .expect("replaced");

    let names = folder_names(&store.run_folder(first.run_id));

    assert_eq!(names, vec!["record.json".to_owned()]);
    // The new run's folder was filled under a staging name; none is left under the root.
    assert_eq!(
        folder_names(store.root()),
        vec![first.run_id.hyphenated().to_string()]
    );
}

#[test]
fn a_list_and_a_get_skip_a_run_folder_still_being_filled() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let filling = Uuid::new_v4();
    let staging = store
        .root()
        .join(format!(".staging-{}", filling.hyphenated()));
    fs::create_dir(&staging).expect("a folder being filled");

    let listing = store.list().expect("lists");

    assert!(listing.records.is_empty());
    assert!(listing.unreadable.is_empty());
    assert_eq!(store.get(filling).expect("reads"), None);
}

#[test]
fn the_file_store_gives_each_run_an_output_place_in_its_own_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let run_id = Uuid::new_v4();

    let output = store
        .output_path(run_id)
        .expect("the file store keeps output");

    assert_eq!(output, store.run_folder(run_id).join("output.log"));
    assert!(output.starts_with(store.root()));
    assert_eq!(MemoryCommandRunStore::new().output_path(run_id), None);
}

#[test]
fn a_file_store_root_must_be_absolute() {
    let refused = FileCommandRunStore::open("relative/runs").expect_err("relative is refused");
    assert!(matches!(
        refused,
        CommandRunStoreError::RootNotAbsolute { .. }
    ));
}

/// The three ways a run's record breaks: not JSON, an unknown schema version, and no record
/// file in the run's folder. Each returns the folder of the broken run.
fn break_three_runs(store: &FileCommandRunStore) -> [(Uuid, PathBuf); 3] {
    let not_json = record(CommandRunState::Running, 1_000);
    let unknown_version = record(CommandRunState::Running, 1_000);
    let missing = record(CommandRunState::Running, 1_000);
    for broken in [&not_json, &unknown_version, &missing] {
        store.put_new(broken).expect("stored");
    }
    let record_file = |run_id| store.run_folder(run_id).join("record.json");

    fs::write(record_file(not_json.run_id), b"{ not json").expect("overwrite");

    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(record_file(unknown_version.run_id)).expect("read"))
            .expect("the store wrote JSON");
    value["schema_version"] = serde_json::json!(99);
    fs::write(
        record_file(unknown_version.run_id),
        serde_json::to_vec(&value).expect("encode"),
    )
    .expect("overwrite");

    fs::remove_file(record_file(missing.run_id)).expect("remove");

    [not_json, unknown_version, missing].map(|run| (run.run_id, store.run_folder(run.run_id)))
}

#[test]
fn a_list_names_each_broken_record_and_returns_the_readable_ones() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let good = record(CommandRunState::Passed, 500);
    store.put_new(&good).expect("stored");
    let [not_json, unknown_version, missing] = break_three_runs(&store);
    let stray = store.root().join("not-a-run-id");
    fs::create_dir(&stray).expect("a stray folder");

    let listing = store.list().expect("a broken record never stops a list");

    assert_eq!(listing.records, vec![good]);
    let reason_at = |place: &Path| {
        listing
            .unreadable
            .iter()
            .find(|run| run.place == place)
            .map(|run| &run.reason)
    };
    assert_eq!(listing.unreadable.len(), 4);
    assert!(matches!(
        reason_at(&not_json.1),
        Some(RecordReadError::NotJson { .. })
    ));
    assert!(matches!(
        reason_at(&unknown_version.1),
        Some(RecordReadError::UnknownSchemaVersion { found: 99 })
    ));
    assert!(matches!(
        reason_at(&missing.1),
        Some(RecordReadError::Missing)
    ));
    assert!(matches!(
        reason_at(&stray),
        Some(RecordReadError::FolderNameNotRunId)
    ));
}

#[test]
fn a_get_of_a_broken_record_is_a_named_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let [not_json, unknown_version, missing] = break_three_runs(&store);

    for (run_id, place) in [&not_json, &unknown_version, &missing] {
        let (named, named_place, reason) =
            match store.get(*run_id).expect_err("a broken record is not read") {
                CommandRunStoreError::Unreadable {
                    run_id,
                    place,
                    reason,
                } => (run_id, place, reason),
                other => panic!("expected Unreadable, got {other:?}"),
            };
        assert_eq!(named, *run_id);
        assert_eq!(&named_place, place);
        let expected = if *run_id == not_json.0 {
            matches!(reason, RecordReadError::NotJson { .. })
        } else if *run_id == unknown_version.0 {
            matches!(reason, RecordReadError::UnknownSchemaVersion { found: 99 })
        } else {
            matches!(reason, RecordReadError::Missing)
        };
        assert!(expected, "run {run_id}: unexpected reason {reason:?}");
    }
}

/// The JSON of the record file the store wrote for `run_id`.
fn stored_json(store: &FileCommandRunStore, run_id: Uuid) -> serde_json::Value {
    let bytes = fs::read(store.run_folder(run_id).join("record.json")).expect("the record reads");
    serde_json::from_slice(&bytes).expect("the store wrote JSON")
}

/// Writes `value` over the record file of `run_id`.
fn overwrite_json(store: &FileCommandRunStore, run_id: Uuid, value: &serde_json::Value) {
    let bytes = serde_json::to_vec(value).expect("encodes");
    fs::write(store.run_folder(run_id).join("record.json"), bytes).expect("overwrite");
}

#[test]
fn a_record_the_store_writes_has_schema_version_3() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let run = record(CommandRunState::Passed, 1_000);
    store.put_new(&run).expect("stored");

    let value = stored_json(&store, run.run_id);

    assert_eq!(value["schema_version"], serde_json::json!(3));
    // A record that carries a hold is stored at version 3, so an older reader that refuses
    // version 3 never reads it without that hold.
    assert!(value.get("folder_hold").is_some());
}

#[test]
fn a_version_2_record_without_a_hold_reads_as_held_not_recorded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let run = record(CommandRunState::Passed, 1_000);
    store.put_new(&run).expect("stored");
    let mut value = stored_json(&store, run.run_id);
    value["schema_version"] = serde_json::json!(2);
    let fields = value.as_object_mut().expect("an object");
    fields.remove("folder_hold");
    fields.remove("hold_until_released");
    overwrite_json(&store, run.run_id, &value);

    let read = store
        .get(run.run_id)
        .expect("a version-2 record reads")
        .expect("stored");

    assert_eq!(read.schema_version, 2);
    assert_eq!(read.folder_hold, FolderHold::default());
    assert!(read.folder_hold.is_held());
    assert!(!read.hold_until_released);
    let listing = store.list().expect("lists");
    assert!(listing.unreadable.is_empty());
    assert_eq!(listing.records, vec![read]);
}

#[test]
fn a_version_2_record_rewritten_with_a_hold_is_stored_as_version_3() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let old = CommandRunRecord {
        schema_version: 2,
        folder_hold: FolderHold::default(),
        ..record(CommandRunState::Running, 1_000)
    };
    store.put_new(&old).expect("stored");
    let first = stored_json(&store, old.run_id);
    assert_eq!(first["schema_version"], serde_json::json!(2));

    // As the owner does when it marks a run Lost: the record it read, with its new hold.
    let lost = CommandRunRecord {
        state: CommandRunState::Lost,
        ended_at_ms: Some(2_000),
        folder_hold: FolderHold::for_state(CommandRunState::Lost, false),
        ..old
    };
    store.replace(&lost).expect("replaced");

    let value = stored_json(&store, lost.run_id);
    assert_eq!(value["schema_version"], serde_json::json!(3));
    assert_eq!(
        value["folder_hold"],
        serde_json::json!({ "name": "held", "why": "may_still_run" })
    );
}

#[test]
fn a_record_of_a_version_above_3_is_refused_and_named_unreadable() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let run = record(CommandRunState::Passed, 1_000);
    store.put_new(&run).expect("stored");
    // Every field a version-3 record holds is still there: only the version says it is newer.
    let mut value = stored_json(&store, run.run_id);
    value["schema_version"] = serde_json::json!(4);
    overwrite_json(&store, run.run_id, &value);

    let listing = store.list().expect("an unknown version never stops a list");

    assert!(listing.records.is_empty(), "{:?}", listing.records);
    assert_eq!(listing.unreadable.len(), 1);
    assert_eq!(listing.unreadable[0].place, store.run_folder(run.run_id));
    assert!(matches!(
        listing.unreadable[0].reason,
        RecordReadError::UnknownSchemaVersion { found: 4 }
    ));
    match store.get(run.run_id) {
        Err(CommandRunStoreError::Unreadable {
            run_id,
            reason: RecordReadError::UnknownSchemaVersion { found: 4 },
            ..
        }) => assert_eq!(run_id, run.run_id),
        other => panic!("expected the unknown version to be unreadable, got {other:?}"),
    }
}

fn folder_names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .expect("the run folder reads")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("a UTF-8 name")
        })
        .collect();
    names.sort();
    names
}

#[test]
fn an_unreadable_record_names_the_absolute_folder_its_bytes_name_and_nothing_else() {
    use serde_json::json;

    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let [not_json, unknown_version, missing] = break_three_runs(&store);
    let mut expected = vec![
        (not_json.1, None),
        (unknown_version.1, Some(PathBuf::from("/work/tree"))),
        (missing.1, None),
    ];
    let cases = [
        (json!({ "schema_version": 99 }), None),
        (json!({ "schema_version": 99, "folder": "work/tree" }), None),
        (json!({ "schema_version": 99, "folder": 7 }), None),
        (json!(["/work/tree"]), None),
        (
            json!({ "schema_version": 99, "folder": "/work/./tree//" }),
            Some(PathBuf::from("/work/tree")),
        ),
        (
            json!({ "folder": "/work/b" }),
            Some(PathBuf::from("/work/b")),
        ),
    ];
    for (value, folder) in cases {
        let run = record(CommandRunState::Running, 1_000);
        store.put_new(&run).expect("stored");
        overwrite_json(&store, run.run_id, &value);
        expected.push((store.run_folder(run.run_id), folder));
    }
    expected.sort();

    let listing = store.list().expect("lists");

    assert!(listing.records.is_empty(), "{:?}", listing.records);
    let found: Vec<(PathBuf, Option<PathBuf>)> = listing
        .unreadable
        .iter()
        .map(|run| (run.place.clone(), run.folder.clone()))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn a_set_aside_run_folder_leaves_the_list_with_its_bytes_and_a_note_beside_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = file_store(&dir);
    let good = record(CommandRunState::Passed, 500);
    store.put_new(&good).expect("stored");
    let [not_json, _, _] = break_three_runs(&store);
    let name = not_json.0.hyphenated().to_string();
    let before = fs::read(not_json.1.join("record.json")).expect("reads");

    let set_aside = store
        .set_aside(&not_json.1, "orch", 7_000)
        .expect("set aside");

    let moved_to = store.root().join(format!(".set-aside-{name}"));
    assert_eq!(set_aside.moved_to, moved_to);
    assert_eq!(
        fs::read(moved_to.join("record.json")).expect("the bytes stay"),
        before
    );
    assert!(
        store
            .root()
            .join(format!(".set-aside-{name}.json"))
            .is_file()
    );
    let listing = store.list().expect("lists");
    assert_eq!(listing.records, vec![good.clone()]);
    assert_eq!(listing.unreadable.len(), 2, "{:?}", listing.unreadable);
    assert!(listing.unreadable.iter().all(|run| run.place != not_json.1));
    assert!(matches!(store.get(not_json.0), Ok(None)));
    assert_eq!(
        store
            .set_aside(&not_json.1, "someone else", 8_000)
            .expect("twice is safe"),
        set_aside
    );
    assert!(matches!(
        store.set_aside(&store.run_folder(good.run_id), "orch", 9_000),
        Err(CommandRunStoreError::SetAsideReadable { run_id, .. }) if run_id == good.run_id
    ));
}
