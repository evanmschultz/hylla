//! The command runs' start-up pass, heard through its host's report.
//!
//! A test of `mark_lost_at_start` alone cannot fail when the host drops what the pass found, so
//! every test here goes through a host. No test sleeps to pass time: the real host reads a fake
//! clock that never moves, and each wait is a bounded receive that names what it waited for. No
//! test writes a file.

use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::future::BoxFuture;
use hylla_runtime::command_run::{
    COMMAND_RUN_PIECE, COMMAND_RUN_RETRY_INTERVAL, COMMAND_RUN_SCHEMA_VERSION, CommandRunListing,
    CommandRunOwner, CommandRunRecord, CommandRunState, CommandRunStore, CommandRunStoreError,
    FolderHold, MemoryCommandRunStore, RecordReadError, StartUpPass, UnreadableRun,
    register_command_runs,
};
use hylla_runtime::core_host::{
    CallKind, CoreHost, CoreRegistry, ForkLock, HostClock, HostConfig, HostLimits, HostReport,
    PieceNote, ShutdownOutcome, TestHost,
};
use uuid::Uuid;

/// The failure bound of every wait. A passing test never waits this long.
const BOUND: Duration = Duration::from_secs(10);

const LONGEST: u64 = 60;
const T0: u64 = 1_000;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// A clock that stays at one time. A sleep to a later time never ends; the host is stopped
/// instead.
struct StillClock {
    now: SystemTime,
    /// Each time the host asked to wake.
    asked: Mutex<Vec<SystemTime>>,
    asked_signal: Condvar,
}

impl StillClock {
    fn new(now: SystemTime) -> Arc<Self> {
        Arc::new(Self {
            now,
            asked: Mutex::new(Vec::new()),
            asked_signal: Condvar::new(),
        })
    }

    /// Waits until the host has asked to sleep until `wake`: it has done all it had to do.
    fn wait_for_sleep_until(&self, wake: SystemTime) {
        let asked = self.asked.lock().expect("no test thread panicked");
        let (asked, timeout) = self
            .asked_signal
            .wait_timeout_while(asked, BOUND, |asked| !asked.contains(&wake))
            .expect("no test thread panicked");
        assert!(
            !timeout.timed_out(),
            "waited {BOUND:?} for the host to sleep until {wake:?}; it asked {asked:?}"
        );
    }
}

impl HostClock for StillClock {
    fn now(&self) -> SystemTime {
        self.now
    }

    fn sleep_until(&self, wake: SystemTime) -> BoxFuture<'static, ()> {
        self.asked
            .lock()
            .expect("no test thread panicked")
            .push(wake);
        self.asked_signal.notify_all();
        if wake <= self.now {
            Box::pin(async {})
        } else {
            Box::pin(futures::future::pending())
        }
    }
}

/// The host's reports, read with a bounded wait.
struct Reports(Receiver<HostReport>);

impl Reports {
    /// Every report up to and including the first that `done` accepts.
    fn until(&self, what: &str, done: impl Fn(&HostReport) -> bool) -> Vec<HostReport> {
        let mut seen = Vec::new();
        loop {
            match self.0.recv_timeout(BOUND) {
                Ok(report) => {
                    let last = done(&report);
                    seen.push(report);
                    if last {
                        return seen;
                    }
                }
                Err(_) => panic!("waited {BOUND:?} for {what}; saw {seen:?}"),
            }
        }
    }

    /// Every report that has arrived so far, without waiting.
    fn drain(&self) -> Vec<HostReport> {
        self.0.try_iter().collect()
    }
}

fn spawn(registry: CoreRegistry, clock: &Arc<StillClock>) -> (CoreHost, Reports) {
    let (tx, rx) = mpsc::channel();
    let config = HostConfig {
        limits: HostLimits {
            longest_sleep: Duration::from_secs(LONGEST),
            piece_limit: Duration::from_secs(10),
            shutdown_limit: Duration::from_secs(1),
        },
        clock: Arc::clone(clock) as Arc<dyn HostClock>,
        report: Box::new(move |report| {
            // The test may have stopped reading; the report is then dropped.
            let _ = tx.send(report);
        }),
        fork_lock: ForkLock::new(),
    };
    let host = CoreHost::spawn(registry, config).expect("the host starts");
    (host, Reports(rx))
}

fn stop(host: CoreHost) {
    assert_eq!(host.shutdown(), ShutdownOutcome::Finished);
}

fn pass_ran(report: &HostReport) -> bool {
    matches!(
        report,
        HostReport::Ran { piece, call: CallKind::Start, .. } if *piece == COMMAND_RUN_PIECE
    )
}

fn pass_failed(report: &HostReport) -> bool {
    matches!(
        report,
        HostReport::Failed { piece, call: CallKind::Start, .. } if *piece == COMMAND_RUN_PIECE
    )
}

/// Each note the start-up pass gave the host's report.
fn pass_notes(reports: &[HostReport]) -> Vec<&PieceNote> {
    reports
        .iter()
        .filter_map(|report| match report {
            HostReport::Noted {
                piece,
                call: CallKind::Start,
                note,
            } if *piece == COMMAND_RUN_PIECE => Some(note),
            _ => None,
        })
        .collect()
}

fn any_note(reports: &[HostReport]) -> bool {
    reports
        .iter()
        .any(|report| matches!(report, HostReport::Noted { .. }))
}

/// A store in memory that fails to replace one chosen run, lists chosen unreadable records, or
/// fails its list.
#[derive(Default)]
struct TestStore {
    inner: MemoryCommandRunStore,
    replace_fails_for: Option<Uuid>,
    /// The text of the failed replace's error, or [`DISK_FULL`].
    replace_failure_text: Option<&'static str>,
    unreadable_at: Vec<PathBuf>,
    list_fails: bool,
}

const DISK_FULL: &str = "the disk is full";

fn replace_failure_place(run_id: Uuid) -> PathBuf {
    PathBuf::from(format!("/runs/{run_id}/record.json"))
}

impl CommandRunStore for TestStore {
    fn put_new(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        self.inner.put_new(record)
    }

    fn replace(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        if self.replace_fails_for == Some(record.run_id) {
            return Err(CommandRunStoreError::Io {
                place: replace_failure_place(record.run_id),
                source: io::Error::other(self.replace_failure_text.unwrap_or(DISK_FULL)),
            });
        }
        self.inner.replace(record)
    }

    fn get(&self, run_id: Uuid) -> Result<Option<CommandRunRecord>, CommandRunStoreError> {
        self.inner.get(run_id)
    }

    fn list(&self) -> Result<CommandRunListing, CommandRunStoreError> {
        if self.list_fails {
            return Err(CommandRunStoreError::Io {
                place: PathBuf::from("/runs"),
                source: io::Error::other("the store's folder is gone"),
            });
        }
        let mut listing = self.inner.list()?;
        for place in &self.unreadable_at {
            listing.unreadable.push(UnreadableRun {
                place: place.clone(),
                reason: RecordReadError::Missing,
            });
        }
        Ok(listing)
    }

    fn output_path(&self, _run_id: Uuid) -> Option<PathBuf> {
        None
    }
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
        asked_at_ms: 1_000,
        started_at_ms: (state != CommandRunState::Asked).then_some(2_000),
        ended_at_ms: state.is_final().then_some(3_000),
        state,
        output_path: None,
        output_bytes: 0,
        output_bytes_cut: 0,
        depends_on: None,
        folder_hold: FolderHold::for_state(state, false),
        hold_until_released: false,
    }
}

const BROKEN_PLACE: &str = "/runs/broken";

/// A store that fills all three lists of the pass, and the ids of the run it marks and the run
/// it cannot mark.
struct ThreeEntries {
    owner: Arc<CommandRunOwner<TestStore>>,
    lost: Uuid,
    held: Uuid,
}

fn three_entries() -> ThreeEntries {
    let lost = stored(CommandRunState::Running, "/work/a");
    let held = stored(CommandRunState::Asked, "/work/b");
    let store = TestStore {
        replace_fails_for: Some(held.run_id),
        unreadable_at: vec![PathBuf::from(BROKEN_PLACE)],
        ..TestStore::default()
    };
    store.put_new(&lost).expect("stored");
    store.put_new(&held).expect("stored");
    ThreeEntries {
        owner: Arc::new(CommandRunOwner::new(store)),
        lost: lost.run_id,
        held: held.run_id,
    }
}

fn registry_over(owner: &Arc<CommandRunOwner<TestStore>>) -> CoreRegistry {
    let mut registry = CoreRegistry::new();
    register_command_runs(&mut registry, Arc::clone(owner));
    registry
}

/// Checks that `note` is the pass over [`three_entries`] and names each entry.
fn assert_names_all_three(note: &PieceNote, entries: &ThreeEntries) {
    let pass = note
        .downcast_ref::<StartUpPass>()
        .expect("the note holds the start-up pass");
    let lost: Vec<Uuid> = pass
        .marked_lost
        .iter()
        .map(|record| record.run_id)
        .collect();
    assert_eq!(lost, vec![entries.lost]);
    assert_eq!(pass.marked_lost[0].state, CommandRunState::Lost);
    let not_marked: Vec<(Uuid, String)> = pass
        .not_marked
        .iter()
        .map(|run| (run.run_id, run.reason.to_string()))
        .collect();
    let held_place = replace_failure_place(entries.held);
    assert_eq!(
        not_marked,
        vec![(
            entries.held,
            format!("{}: {DISK_FULL}", held_place.display())
        )]
    );
    let unreadable: Vec<(PathBuf, String)> = pass
        .unreadable
        .iter()
        .map(|run| (run.place.clone(), run.reason.to_string()))
        .collect();
    assert_eq!(
        unreadable,
        vec![(
            PathBuf::from(BROKEN_PLACE),
            "the record file is missing".to_owned()
        )]
    );
    let line = format!(
        "command runs at start: 1 marked lost, 1 not marked, 1 unreadable; marked lost {}; \
         not marked {}: {}: {DISK_FULL}; unreadable \"{BROKEN_PLACE}\": the record file is missing",
        entries.lost,
        entries.held,
        held_place.display(),
    );
    assert_eq!(note.line(), line);
    assert_eq!(note.to_string(), line);
}

#[test]
fn the_real_host_reports_what_the_pass_found_before_the_pass_ran() {
    let entries = three_entries();
    let clock = StillClock::new(at(T0));
    let (host, reports) = spawn(registry_over(&entries.owner), &clock);

    let seen = reports.until("the start-up pass to return", pass_ran);
    let notes = pass_notes(&seen);
    assert_eq!(notes.len(), 1, "saw {seen:?}");
    assert_names_all_three(notes[0], &entries);
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    let later = reports.drain();
    assert!(!any_note(&later), "one note only; later saw {later:?}");

    let store = entries.owner.store();
    let lost = store.get(entries.lost).expect("reads").expect("stored");
    assert_eq!(lost.state, CommandRunState::Lost);
    let held = store.get(entries.held).expect("reads").expect("stored");
    assert_eq!(held.state, CommandRunState::Asked);
    stop(host);
}

#[tokio::test]
async fn the_test_host_returns_what_the_pass_found_in_its_call() {
    let entries = three_entries();
    let mut host = TestHost::new(registry_over(&entries.owner));

    let call = host.start(at(T0)).await;

    assert_eq!(call.results.len(), 1);
    let ran = call.results[0]
        .as_ref()
        .expect("the start-up pass succeeds");
    assert_eq!(ran.piece, COMMAND_RUN_PIECE);
    // One run is not marked, so the pass asks to wake for the tick's retry.
    assert_eq!(ran.wake_at, Some(at(T0) + COMMAND_RUN_RETRY_INTERVAL));
    assert_eq!(call.notes.len(), 1, "saw {:?}", call.notes);
    assert_eq!(call.notes[0].piece, COMMAND_RUN_PIECE);
    assert_names_all_three(&call.notes[0].note, &entries);
}

#[test]
fn a_pass_that_found_nothing_is_still_reported_once() {
    let owner = Arc::new(CommandRunOwner::new(TestStore::default()));
    let clock = StillClock::new(at(T0));
    let (host, reports) = spawn(registry_over(&owner), &clock);

    let seen = reports.until("the start-up pass to return", pass_ran);
    let notes = pass_notes(&seen);
    assert_eq!(notes.len(), 1, "saw {seen:?}");
    let pass = notes[0]
        .downcast_ref::<StartUpPass>()
        .expect("the note holds the start-up pass");
    assert!(pass.marked_lost.is_empty());
    assert!(pass.not_marked.is_empty());
    assert!(pass.unreadable.is_empty());
    assert_eq!(
        notes[0].line(),
        "command runs at start: 0 marked lost, 0 not marked, 0 unreadable"
    );
    stop(host);
}

#[test]
fn a_pass_whose_list_fails_is_the_pieces_failure_with_no_note() {
    let owner = Arc::new(CommandRunOwner::new(TestStore {
        list_fails: true,
        ..TestStore::default()
    }));
    let clock = StillClock::new(at(T0));
    let (host, reports) = spawn(registry_over(&owner), &clock);

    let mut seen = reports.until("the start-up pass to fail", pass_failed);
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    seen.extend(reports.drain());

    assert!(!any_note(&seen), "saw {seen:?}");
    assert!(!seen.iter().any(pass_ran), "saw {seen:?}");
    let failures: Vec<String> = seen
        .iter()
        .filter_map(|report| match report {
            HostReport::Failed { error, .. } => Some(error.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(failures, vec!["/runs: the store's folder is gone"]);
    stop(host);
}

#[tokio::test]
async fn a_pass_whose_list_fails_leaves_no_note_in_the_test_hosts_call() {
    let owner = Arc::new(CommandRunOwner::new(TestStore {
        list_fails: true,
        ..TestStore::default()
    }));
    let mut host = TestHost::new(registry_over(&owner));

    let call = host.start(at(T0)).await;

    assert_eq!(call.results.len(), 1);
    let failed = call.results[0]
        .as_ref()
        .expect_err("the start-up pass fails");
    assert_eq!(failed.piece, COMMAND_RUN_PIECE);
    assert!(call.notes.is_empty(), "saw {:?}", call.notes);
}

/// The line the start-up pass gives the test host over `store`.
async fn pass_line(store: TestStore) -> (StartUpPass, String) {
    let owner = Arc::new(CommandRunOwner::new(store));
    let mut host = TestHost::new(registry_over(&owner));
    let call = host.start(at(T0)).await;
    assert_eq!(call.notes.len(), 1, "saw {:?}", call.notes);
    let note = call.notes.into_iter().next().expect("one note").note;
    let line = note.line().to_owned();
    let pass = note
        .downcast::<StartUpPass>()
        .expect("the note holds the start-up pass");
    (pass, line)
}

const FORGED: &str = "command runs at start: 0 marked lost, 0 not marked, 0 unreadable";

#[tokio::test]
async fn a_place_named_with_a_newline_cannot_forge_a_second_line() {
    let place = PathBuf::from(format!("/runs/x\n{FORGED}"));
    let (pass, line) = pass_line(TestStore {
        unreadable_at: vec![place.clone()],
        ..TestStore::default()
    })
    .await;

    assert!(!line.contains('\n'), "the line holds a newline: {line:?}");
    assert_eq!(
        line,
        "command runs at start: 0 marked lost, 0 not marked, 1 unreadable; unreadable \
         \"/runs/x\\ncommand runs at start: 0 marked lost, 0 not marked, 0 unreadable\": \
         the record file is missing"
    );
    assert_eq!(pass.unreadable.len(), 1);
    assert_eq!(pass.unreadable[0].place, place);
}

#[tokio::test]
async fn a_reason_with_a_newline_stays_on_the_line() {
    let held = stored(CommandRunState::Running, "/work/a");
    let store = TestStore {
        replace_fails_for: Some(held.run_id),
        replace_failure_text: Some("the disk is full\ncommand runs at start: forged"),
        ..TestStore::default()
    };
    store.put_new(&held).expect("stored");
    let (pass, line) = pass_line(store).await;

    assert!(!line.contains('\n'), "the line holds a newline: {line:?}");
    assert_eq!(
        line,
        format!(
            "command runs at start: 0 marked lost, 1 not marked, 0 unreadable; not marked {}: \
             {}: the disk is full\\ncommand runs at start: forged",
            held.run_id,
            replace_failure_place(held.run_id).display(),
        )
    );
    assert_eq!(pass.not_marked.len(), 1);
    assert_eq!(
        pass.not_marked[0].reason.to_string(),
        format!(
            "{}: the disk is full\ncommand runs at start: forged",
            replace_failure_place(held.run_id).display(),
        )
    );
}

/// The run id and the line of a pass over one live run whose mark fails with `reason`.
async fn line_with_reason(reason: &'static str) -> (Uuid, String) {
    let held = stored(CommandRunState::Running, "/work/a");
    let store = TestStore {
        replace_fails_for: Some(held.run_id),
        replace_failure_text: Some(reason),
        ..TestStore::default()
    };
    store.put_new(&held).expect("stored");
    let (_, line) = pass_line(store).await;
    (held.run_id, line)
}

#[tokio::test]
async fn a_reason_with_a_backslash_and_n_reads_apart_from_one_with_a_newline() {
    let (slash_id, slash_line) = line_with_reason("the disk is full\\nforged").await;
    let (newline_id, newline_line) = line_with_reason("the disk is full\nforged").await;

    let expected = |run_id: Uuid, escaped: &str| {
        format!(
            "command runs at start: 0 marked lost, 1 not marked, 0 unreadable; not marked \
             {run_id}: {}: the disk is full{escaped}forged",
            replace_failure_place(run_id).display(),
        )
    };
    assert_eq!(slash_line, expected(slash_id, "\\\\n"));
    assert_eq!(newline_line, expected(newline_id, "\\n"));
    let without_id = |line: &str, run_id: Uuid| line.replace(&run_id.to_string(), "<id>");
    assert_ne!(
        without_id(&slash_line, slash_id),
        without_id(&newline_line, newline_id),
        "a backslash and n reads like a newline"
    );
}

fn unreadable_places(count: usize) -> Vec<PathBuf> {
    (0..count)
        .map(|index| PathBuf::from(format!("/runs/broken-{index:03}")))
        .collect()
}

#[tokio::test]
async fn the_line_lists_at_most_the_cap_of_each_kind_and_counts_the_rest() {
    let cap = StartUpPass::LINE_LIST_CAP;
    assert_eq!(cap, 20);
    let places = unreadable_places(cap + 3);
    let (pass, line) = pass_line(TestStore {
        unreadable_at: places.clone(),
        ..TestStore::default()
    })
    .await;

    let mut expected = format!(
        "command runs at start: 0 marked lost, 0 not marked, {} unreadable",
        cap + 3
    );
    for place in &places[..cap] {
        expected.push_str(&format!(
            "; unreadable {place:?}: the record file is missing"
        ));
    }
    expected.push_str("; and 3 more unreadable");
    assert_eq!(line, expected);
    let kept: Vec<PathBuf> = pass
        .unreadable
        .iter()
        .map(|run| run.place.clone())
        .collect();
    assert_eq!(kept, places, "the typed pass keeps every entry");
}

#[tokio::test]
async fn the_line_lists_all_of_a_kind_at_the_cap_with_no_more() {
    let cap = StartUpPass::LINE_LIST_CAP;
    let (pass, line) = pass_line(TestStore {
        unreadable_at: unreadable_places(cap),
        ..TestStore::default()
    })
    .await;

    assert_eq!(line.matches("; unreadable ").count(), cap, "{line}");
    assert!(!line.contains("more"), "{line}");
    assert_eq!(pass.unreadable.len(), cap);
}
