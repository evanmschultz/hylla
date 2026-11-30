//! A state folder an older service wrote, opened by this one, stopped and opened again. The older
//! records carry no texts stamp: a run's reason names a path, its held reason names a lock path,
//! and its notices' bodies, session, card and a delivery reason name argv and paths. Each open
//! shows the requester none of that in its list, result, wait end and notices, keeps every run id,
//! held claim, key record, notice id and delivery as stored, starts and replays nothing (a run the
//! older service left queued is cancelled once, never run), and never hands out an acked notice.
//! These older records name ada's lane as their holder and session, so the lane sees them. The
//! older metas carry no grant: they read back with none, gain no grant field, and are shown only to
//! their lane; the same session presenting a granted credential sees none of them.
//!
//! A run in the shape the credential-era service wrote it, whose holder is no folder name and
//! whose record carries a grant, is shown to no lane. At the first open its owed notices are
//! failed once, with a plain reason and one audit line each; a claim stays uncertain.

use serde_json::{Value, json};

use super::admission_tests::{Harness, HoldProbe, OutputProbe, result_of, slot_path};
use super::console::PIPE_GONE;
use super::leftover_tick_tests::{PGID, PID, START, child_lives, lost_run, output_of, tick};
use super::operator_job_tests::until;
use super::reconcile_tests::{console, events, meta, reconcile};
use super::requester_text::DETAIL;
use super::*;
use crate::heavy_queue::fixture_runner::NO_EOF;
use crate::heavy_queue::identity::GrantRef;
use crate::heavy_queue::outbox::{NO_OWNER, NOTICES_DIR};
use crate::heavy_queue::protocol::CAPACITY_HELD;
use crate::heavy_queue::store::{OUTPUT_FILE, RESTARTED};

/// A folder name the older records put in paths.
const PATH_MARK: &str = "PATHMARK-4e1c";
/// A word the older records put in argv.
const CONFIG_MARK: &str = "CFGMARK-55b0";
const EPOCH: &str = "4e1c55b04e1c55b04e1c55b04e1c55b0";
const R1: RunId = RunId(1);
const R2: RunId = RunId(2);
const R3: RunId = RunId(3);

/// The meta of run `id` as the older service wrote it: `fields` over a cancelled run of ada's
/// session.
fn older_meta(id: RunId, now: u64, fields: Value) -> Value {
    let mut meta = json!({
        "id": id.0,
        "holder": "ada",
        "key": format!("k{}", id.0),
        "session": "ada",
        "epoch": EPOCH,
        "request_hash": format!("hash-older-{id}"),
        "checkout": format!("/{PATH_MARK}/lanes/wt-ada"),
        "argv": ["cargo", "check", CONFIG_MARK],
        "env_keys": [],
        "state": "cancelled",
        "reason": null,
        "interrupted": null,
        "submitted_at": now - 120,
        "slot": null,
        "lock_line": null,
        "lock_released_at": null,
        "held": null,
        "evidence": null,
        "child_pid": null,
        "pgid": null,
        "child_start_time": null,
        "started_at": null,
        "ended_at": now - 60,
        "code": null,
        "acked": false,
        "output_removed_at": null,
    });
    for (key, value) in fields.as_object().unwrap() {
        meta[key] = value.clone();
    }
    meta
}

/// One notice of run `id` as the older service kept it: `fields` over a pending one.
fn older_notice(id: RunId, kind: EventKind, now: u64, body: String, fields: Value) -> Value {
    let mut record = json!({
        "event": {
            "id": EventId::of(EPOCH, id, kind).0,
            "run": id.0,
            "kind": kind.as_str(),
            "holder": "ada",
            "session": format!("{CONFIG_MARK}-session"),
            "card": format!("/{PATH_MARK}/card"),
            "body": body,
        },
        "delivery": { "state": "pending", "attempts": 0, "next_at": now - 120 },
        "sends": 0,
        "in_flight": false,
        "maybe_sent": false,
        "last_reason": null,
        "claimed": false,
        "created_at": now - 120,
        "updated_at": now - 60,
    });
    for (key, value) in fields.as_object().unwrap() {
        record[key] = value.clone();
    }
    record
}

/// Run `id`'s notices file as the older service wrote it.
fn older_notices(id: RunId, now: u64, events: Vec<Value>) -> Value {
    json!({
        "epoch": EPOCH,
        "run": id.0,
        "holder": "ada",
        "requester": "ada",
        "submitted_at": now - 120,
        "events": events,
    })
}

/// The key record of run `id` as the older service wrote it, in state `state`.
fn older_key(id: RunId, now: u64, state: &str) -> Value {
    json!({
        "id": id.0,
        "request_hash": format!("hash-older-{id}"),
        "state": state,
        "code": null,
        "updated_at": now - 60,
    })
}

/// The older service's records, as written, each with the file it lives in.
struct Older {
    /// The records no open changes.
    files: Vec<(PathBuf, Value)>,
    /// The acked submitted notice of r3, which the older service left queued.
    r3_submitted: Value,
}

impl Older {
    /// Lays out run r1, cancelled with its slot claim held, its submitted notice pending and its
    /// ended notice acked; run r2, refused at dispatch with no claim, its submitted notice acked
    /// and its ended notice uncertain; and run r3, still queued, its submitted notice acked. Each
    /// run has its key record.
    fn write(state_dir: &Path, now: u64) -> Self {
        let held = format!("r1 failed after /{PATH_MARK}/locks/one.lock was taken");
        let r1 = older_meta(
            R1,
            now,
            json!({
                "reason": format!("admission failed: /{PATH_MARK}/state"),
                "slot": slot_path(0),
                "lock_line": "ada run=r1 pid=1",
                "held": held,
            }),
        );
        let r2 = older_meta(
            R2,
            now,
            json!({
                "reason": format!(
                    "{DISPATCH_REFUSED}: the jobs value in /{PATH_MARK}/.hylla/cargo-build.toml \
                     changed"
                ),
            }),
        );
        let argv = format!("cargo check {CONFIG_MARK} in /{PATH_MARK}/lanes/wt-ada");
        let acked = |item: &str| {
            json!({
                "delivery": { "state": "delivered", "item_id": item },
                "sends": 1,
                "maybe_sent": true,
                "claimed": true,
            })
        };
        let r1_notices = older_notices(
            R1,
            now,
            vec![
                older_notice(
                    R1,
                    EventKind::Submitted,
                    now,
                    format!("r1 submitted by ada: {argv}"),
                    json!({}),
                ),
                older_notice(
                    R1,
                    EventKind::Ended,
                    now,
                    format!("r1 ended cancelled: admission failed: /{PATH_MARK}/state"),
                    acked("entry-older-1"),
                ),
            ],
        );
        let lost = format!("the board at /{PATH_MARK}/board.sock did not answer");
        let r2_notices = older_notices(
            R2,
            now,
            vec![
                older_notice(
                    R2,
                    EventKind::Submitted,
                    now,
                    format!("r2 submitted by ada: {argv}"),
                    acked("entry-older-2"),
                ),
                older_notice(
                    R2,
                    EventKind::Ended,
                    now,
                    format!("r2 ended cancelled: refused at dispatch in /{PATH_MARK}"),
                    json!({
                        "delivery": { "state": "uncertain", "reason": lost },
                        "last_reason": lost,
                        "sends": 1,
                        "maybe_sent": true,
                        "claimed": true,
                    }),
                ),
            ],
        );
        let r3 = older_meta(R3, now, json!({ "state": "queued", "ended_at": null }));
        let r3_submitted = older_notice(
            R3,
            EventKind::Submitted,
            now,
            format!("r3 submitted by ada: {argv}"),
            acked("entry-older-3"),
        );
        let r3_notices = older_notices(R3, now, vec![r3_submitted.clone()]);
        let notices = state_dir.join(NOTICES_DIR);
        let keys = state_dir.join("state/keys/ada");
        let files = vec![
            (state_dir.join("runs/r1/meta.json"), r1),
            (state_dir.join("runs/r2/meta.json"), r2),
            (notices.join(format!("{EPOCH}-r1.json")), r1_notices),
            (notices.join(format!("{EPOCH}-r2.json")), r2_notices),
            (keys.join("k1.json"), older_key(R1, now, "cancelled")),
            (keys.join("k2.json"), older_key(R2, now, "cancelled")),
        ];
        let recovered = [
            (state_dir.join("runs/r3/meta.json"), r3),
            (notices.join(format!("{EPOCH}-r3.json")), r3_notices),
            (keys.join("k3.json"), older_key(R3, now, "queued")),
        ];
        for (path, value) in files.iter().chain(&recovered) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
        }
        for run in ["r1", "r2", "r3"] {
            fs::write(state_dir.join("runs").join(run).join(OUTPUT_FILE), "").unwrap();
        }
        let state = state_dir.join("state");
        fs::write(state.join("next_id"), "4\n").unwrap();
        fs::write(state.join("epoch"), format!("{EPOCH} 4\n")).unwrap();
        Self {
            files,
            r3_submitted,
        }
    }

    /// The file at `path` as it is on disk now.
    fn on_disk(path: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    /// Every file the older service wrote is on disk as it wrote it.
    fn assert_unchanged(&self) {
        for (path, value) in &self.files {
            assert_eq!(&Self::on_disk(path), value, "{}", path.display());
        }
    }

    /// The stored event `kind` of run `id`, as written.
    fn notice(&self, id: RunId, kind: EventKind) -> &Value {
        let name = format!("{EPOCH}-{id}.json");
        let (_, file) = self
            .files
            .iter()
            .find(|(path, _)| path.file_name().unwrap().to_string_lossy() == name)
            .unwrap();
        let events = file["events"].as_array().unwrap();
        events
            .iter()
            .find(|e| e["event"]["kind"] == kind.as_str())
            .unwrap()
    }
}

/// `shown`, as the JSON line its requester receives, names neither marker and no path of the
/// state folder.
fn assert_told_nothing(h: &Harness, what: &str, shown: &impl serde::Serialize) {
    let text = serde_json::to_string(shown).unwrap();
    for mark in [PATH_MARK, CONFIG_MARK] {
        assert!(!text.contains(mark), "{what}: {text}");
    }
    let state_dir = h.config.state_dir.display().to_string();
    assert!(!text.contains(&state_dir), "{what}: {text}");
}

fn r1_reason() -> String {
    format!("cancelled; {DETAIL}")
}

fn r2_reason() -> String {
    format!("{DISPATCH_REFUSED}: {DETAIL}")
}

/// The records of a notices reply to `op`, which tells ada nothing of the older records' texts.
fn notices_reply(h: &Harness, what: &str, op: &Op) -> Vec<Record> {
    let reply = h.client().call(op).unwrap();
    assert_told_nothing(h, what, &reply);
    match reply {
        Reply::Notices { records } => records,
        other => panic!("{what} gave {other:?}"),
    }
}

/// Ada's owed notices, as a look shows them.
fn notices_of(h: &Harness) -> Vec<Record> {
    let op = Op::Notices {
        from: h.creds["ada"].clone(),
    };
    notices_reply(h, "the notices", &op)
}

/// The notices a claim of ada's hands out.
fn claim(h: &Harness) -> Vec<Record> {
    let op = Op::NoticesClaim {
        from: h.creds["ada"].clone(),
    };
    notices_reply(h, "the claim", &op)
}

fn ids(records: &[Record]) -> Vec<EventId> {
    records.iter().map(|r| r.event.id.clone()).collect()
}

/// What ada's list, results and wait ends show of the older runs, the same at every open, and
/// that nothing started or touched a slot.
fn assert_runs_shown(h: &Harness) {
    let view = h.list_as("ada");
    assert_told_nothing(h, "the list", &view);
    assert_eq!(
        view.held.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![R1],
        "{view:?}"
    );
    let held = &view.held[0];
    assert_eq!(held.state, State::Cancelled, "{view:?}");
    assert_eq!(held.reason, Some(r1_reason()), "{view:?}");
    assert_eq!(held.held.as_deref(), Some(CAPACITY_HELD), "{view:?}");
    let finished: Vec<RunId> = view.finished.iter().map(|r| r.id).collect();
    assert!(finished.contains(&R2) && finished.contains(&R3), "{view:?}");
    let r2 = view.finished.iter().find(|r| r.id == R2).unwrap();
    assert_eq!(r2.reason, Some(r2_reason()), "{view:?}");
    assert_eq!(r2.held, None, "{view:?}");
    assert!(
        view.running.is_empty() && view.queued.is_empty(),
        "{view:?}"
    );

    for (id, reason, held) in [
        (R1, r1_reason(), Some(CAPACITY_HELD.to_string())),
        (R2, r2_reason(), None),
        (R3, RESTARTED.to_string(), None),
    ] {
        let result = result_of(h, "ada", id);
        assert_told_nothing(h, "a result", &result);
        match &result {
            Reply::RunResult { run } => {
                assert_eq!((run.id, run.state, run.code), (id, State::Cancelled, None));
                assert_eq!(run.reason.as_deref(), Some(reason.as_str()), "{result:?}");
                assert_eq!(run.held, held, "{result:?}");
            }
            other => panic!("not a result: {other:?}"),
        }
        let end = h.wait("ada", id);
        assert_told_nothing(h, "a wait's end", &end);
        assert_eq!(
            end,
            Reply::End {
                id,
                state: State::Cancelled,
                code: None,
                reason: Some(reason),
                held,
            }
        );
    }
    assert!(h.runner.starts().is_empty(), "nothing is replayed");
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.takes.is_empty(), "{:?}", slots.takes);
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
}

/// Every notice in `records` names the session and card of ada's lane in the config.
fn assert_addressed(records: &[Record]) {
    for record in records {
        let event = &record.event;
        assert_eq!(
            (event.session.as_str(), event.card.as_str()),
            ("ada", "lanes-card"),
            "{record:?}"
        );
    }
}

/// The ids of the notices ada is owed at every open: r1's submitted, r2's ended and the ended
/// notice r3 got when its restart cancelled it.
fn owed_ids() -> Vec<EventId> {
    vec![
        EventId::of(EPOCH, R1, EventKind::Submitted),
        EventId::of(EPOCH, R2, EventKind::Ended),
        EventId::of(EPOCH, R3, EventKind::Ended),
    ]
}

fn r3_ended_body() -> String {
    format!("r3 ended cancelled: {RESTARTED}")
}

/// What ada's look at its notices shows, before any claim: r1's submitted notice pending with a
/// body built afresh, r2's ended notice uncertain with its end told and its reasons fixed, and
/// r3's ended notice pending with its end told. The acked notices are not owed.
fn assert_notices_shown(h: &Harness, older: &Older) {
    let records = notices_of(h);
    assert_eq!(ids(&records), owed_ids(), "{records:?}");
    assert_addressed(&records);
    let stored = older.notice(R1, EventKind::Submitted);
    assert_eq!(records[0].event.body, "r1 submitted by ada");
    assert_eq!(
        serde_json::to_value(&records[0].delivery).unwrap(),
        stored["delivery"]
    );
    assert_eq!(
        records[1].event.body,
        format!("r2 ended cancelled: {}", r2_reason())
    );
    let Delivery::Uncertain { reason } = &records[1].delivery else {
        panic!("not uncertain: {:?}", records[1].delivery);
    };
    assert!(reason.contains("audit log"), "{reason}");
    let record = &records[1];
    assert_eq!(
        (record.sends, record.claimed, record.maybe_sent),
        (1, true, true)
    );
    assert_eq!(record.last_reason.as_deref(), Some(DETAIL), "{record:?}");
    assert_eq!(records[2].event.body, r3_ended_body());
    assert!(
        matches!(records[2].delivery, Delivery::Pending { .. }),
        "{records:?}"
    );
}

#[test]
fn an_older_store_reopened_shows_its_requester_no_stored_path_or_argv_and_keeps_every_record() {
    let mut h = Harness::unstarted(&["ada"]);
    let older = Older::write(&h.config.state_dir, unix_now());
    let state_dir = h.config.state_dir.clone();
    let r3_meta = state_dir.join("runs/r3/meta.json");
    let r3_file = state_dir.join(NOTICES_DIR).join(format!("{EPOCH}-r3.json"));

    // The first open cancels the queued r3 once; the second finds it so and writes nothing.
    let mut recovered = None;
    for open in 0..2 {
        if open == 0 {
            h.serve();
        } else {
            h.restart();
        }
        assert_runs_shown(&h);
        assert_notices_shown(&h, &older);
        older.assert_unchanged();
        let r3 = Older::on_disk(&r3_meta);
        assert_eq!(r3["state"], "cancelled", "{r3}");
        assert_eq!(r3["interrupted"], "queued", "{r3}");
        let r3_events = Older::on_disk(&r3_file)["events"].clone();
        assert_eq!(r3_events[0], older.r3_submitted, "the acked notice stays");
        let now = (r3, r3_events);
        assert_eq!(*recovered.get_or_insert_with(|| now.clone()), now);
    }

    // The claim hands out only the pending notices, r1's submitted and r3's ended, with bodies
    // built afresh; the acked notices and the uncertain one are never handed out.
    let r1_submitted = EventId::of(EPOCH, R1, EventKind::Submitted);
    let r3_ended = EventId::of(EPOCH, R3, EventKind::Ended);
    let handed = claim(&h);
    assert_eq!(ids(&handed), vec![r1_submitted, r3_ended], "{handed:?}");
    assert_addressed(&handed);
    assert_eq!(handed[0].event.body, "r1 submitted by ada");
    assert_eq!(handed[1].event.body, r3_ended_body());
    assert!(
        handed
            .iter()
            .all(|r| matches!(r.delivery, Delivery::Claimed { .. })),
        "{handed:?}"
    );
    assert!(claim(&h).is_empty(), "nothing is handed out again");

    // The claim's client never reports. After another open the claim is uncertain, never
    // handed out again, and the acked notices and the other runs' records stay as written.
    h.restart();
    assert_runs_shown(&h);
    let records = notices_of(&h);
    assert_eq!(ids(&records), owed_ids(), "{records:?}");
    assert_addressed(&records);
    for i in [0, 2] {
        assert!(
            matches!(records[i].delivery, Delivery::Uncertain { .. }),
            "{records:?}"
        );
    }
    assert!(claim(&h).is_empty(), "nothing is handed out again");
    assert_eq!(
        Older::on_disk(&r3_file)["events"][0],
        older.r3_submitted,
        "the acked notice stays"
    );
    let notices_dir = h.config.state_dir.join(NOTICES_DIR);
    let r1_file = notices_dir.join(format!("{EPOCH}-r1.json"));
    let r1_events = Older::on_disk(&r1_file)["events"].clone();
    assert_eq!(
        r1_events[1],
        *older.notice(R1, EventKind::Ended),
        "the acked notice stays"
    );
    for (path, value) in &older.files {
        if *path != r1_file {
            assert_eq!(&Older::on_disk(path), value, "{}", path.display());
        }
    }
}

#[test]
fn an_older_run_with_no_grant_is_shown_to_its_ungranted_requester_and_to_no_granted_one() {
    let mut h = Harness::unstarted(&["ada"]);
    let older = Older::write(&h.config.state_dir, unix_now());
    h.serve();
    assert_runs_shown(&h);
    older.assert_unchanged();
    for run in ["r1", "r2", "r3"] {
        let path = h.config.state_dir.join("runs").join(run).join("meta.json");
        let meta = Older::on_disk(&path);
        assert!(meta.get("grant").is_none(), "{meta}");
    }

    // The same session, presenting a grant, sees none of the older runs or their notices.
    let grant = GrantRef {
        assignment_id: "a-ada".into(),
        assignee: "ada".into(),
        generation: 1,
        job: "check".into(),
        card: "card-ada-grant".into(),
    };
    let ungranted = h.creds["ada"].clone();
    let granted = h.issue_granted("ada", "ada", grant);
    h.creds.insert("ada".into(), Requester::Credential(granted));
    let view = h.list_as("ada");
    let rows = [
        &view.running,
        &view.queued,
        &view.lost,
        &view.held,
        &view.finished,
    ];
    assert!(rows.iter().all(|rows| rows.is_empty()), "{view:?}");
    let no_such_run = Reply::Denied {
        reason: NO_SUCH_RUN.into(),
    };
    for id in [R1, R2, R3] {
        assert_eq!(result_of(&h, "ada", id), no_such_run);
        assert_eq!(h.wait("ada", id), no_such_run);
    }
    assert!(notices_of(&h).is_empty());
    assert!(claim(&h).is_empty());
    older.assert_unchanged();

    // Its ungranted requester still sees them as before, and nothing was claimed.
    h.creds.insert("ada".into(), ungranted);
    assert_runs_shown(&h);
    assert_notices_shown(&h, &older);
}

/// The grant the credential-era service bound fable's run to.
fn fable_grant() -> Value {
    json!({
        "assignment_id": "a-fable",
        "assignee": "fable-requester",
        "generation": 1,
        "job": "check",
        "card": "card-fable-grant",
    })
}

/// Lays out run r1 as the credential-era service wrote it: holder `fable`, which names no
/// folder, submitted by the session `fable-requester` under [`fable_grant`], cancelled, with its
/// submitted notice pending and its ended notice claimed. Returns its notices file's path.
fn write_fable(state_dir: &Path, now: u64) -> PathBuf {
    let meta = older_meta(
        R1,
        now,
        json!({
            "holder": "fable",
            "session": "fable-requester",
            "checkout": format!("/{PATH_MARK}/lanes/wt-fable"),
            "grant": fable_grant(),
        }),
    );
    let event = |kind, body: &str, fields| {
        let mut record = older_notice(R1, kind, now, body.into(), fields);
        record["event"]["holder"] = "fable".into();
        record["event"]["session"] = "fable-requester".into();
        record["event"]["card"] = "card-fable-grant".into();
        record
    };
    let submitted = event(EventKind::Submitted, "r1 submitted by fable", json!({}));
    let ended = event(
        EventKind::Ended,
        "r1 ended cancelled",
        json!({
            "delivery": { "state": "claimed", "at": now - 60 },
            "claimed": true,
        }),
    );
    let mut notices = older_notices(R1, now, vec![submitted, ended]);
    notices["holder"] = "fable".into();
    notices["requester"] = "fable-requester".into();
    notices["grant"] = fable_grant();
    let path = state_dir.join(NOTICES_DIR).join(format!("{EPOCH}-r1.json"));
    let files = [
        (state_dir.join("runs/r1/meta.json"), meta),
        (path.clone(), notices),
        (
            state_dir.join("state/keys/fable/k1.json"),
            older_key(R1, now, "cancelled"),
        ),
    ];
    for (file, value) in &files {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, serde_json::to_vec_pretty(value).unwrap()).unwrap();
    }
    fs::write(state_dir.join("runs/r1").join(OUTPUT_FILE), "").unwrap();
    let state = state_dir.join("state");
    fs::write(state.join("next_id"), "2\n").unwrap();
    fs::write(state.join("epoch"), format!("{EPOCH} 2\n")).unwrap();
    path
}

#[test]
fn an_older_granted_run_of_a_holder_that_is_no_lane_is_shown_to_no_lane_and_its_notices_fail_once()
{
    let mut h = Harness::unstarted(&["ada", "bo"]);
    let path = write_fable(&h.config.state_dir, unix_now());
    let no_such_run = Reply::Denied {
        reason: NO_SUCH_RUN.into(),
    };
    let mut settled = None;
    for open in 0..2 {
        if open == 0 {
            h.serve();
        } else {
            h.restart();
        }
        for lane in ["ada", "bo"] {
            let view = h.list_as(lane);
            let rows = [
                &view.running,
                &view.queued,
                &view.lost,
                &view.held,
                &view.finished,
            ];
            assert!(rows.iter().all(|rows| rows.is_empty()), "{lane}: {view:?}");
            assert_eq!(result_of(&h, lane, R1), no_such_run, "{lane}");
            assert_eq!(h.wait(lane, R1), no_such_run, "{lane}");
            let op = Op::Notices {
                from: h.creds[lane].clone(),
            };
            let records = notices_reply(&h, "a lane's notices", &op);
            assert!(records.is_empty(), "{lane}: {records:?}");
        }
        // The pending notice is failed with the plain reason; the claim stays uncertain, since its
        // client may have written it.
        let stored = Older::on_disk(&path)["events"].clone();
        assert_eq!(
            stored[0]["delivery"],
            json!({ "state": "failed", "reason": NO_OWNER }),
            "{stored}"
        );
        assert_eq!(stored[1]["delivery"]["state"], "uncertain", "{stored}");
        let audited = events(&h, "notice-no-owner");
        assert_eq!(audited.len(), 1, "once, at the first open: {audited:?}");
        assert_eq!(audited[0]["holder"], "fable", "{audited:?}");
        assert_eq!(audited[0]["reason"], NO_OWNER, "{audited:?}");
        assert_eq!(
            audited[0]["notice"],
            EventId::of(EPOCH, R1, EventKind::Submitted).0
        );
        let now = stored;
        assert_eq!(*settled.get_or_insert_with(|| now.clone()), now);
    }
    assert!(h.runner.starts().is_empty(), "nothing is replayed");
}

/// Writes the identity file an older program wrote beside the output file at `output`, which it
/// makes empty: the output's device and inode alone, so it records no hold file.
fn older_identity(output: &Path) {
    use std::os::unix::fs::MetadataExt;
    fs::write(output, "").unwrap();
    let made = fs::metadata(output).unwrap();
    let id = crate::heavy_queue::store::output_id_path(output);
    fs::write(id, format!("{} {}\n", made.dev(), made.ino())).unwrap();
}

/// The harness with the scheduler's own free on and the real output and hold probes.
fn ticking_real() -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo"]);
    h.leftover_tick = true;
    h.slots.state.lock().unwrap().whole_lines = true;
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.outputs = OutputProbe::Real;
        procs.holds = HoldProbe::Real;
    }
    h.serve();
    h
}

#[test]
fn a_run_an_older_program_kept_for_no_eof_is_freed_after_a_restart_only_on_the_operators_word() {
    let mut h = ticking_real();
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    // A member of the run's group stays until the restart, so nothing is freed before it.
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    older_identity(&output_of(&h, a));
    h.runner.finish_held(a, NO_EOF);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    h.restart();
    h.processes.state.lock().unwrap().groups.clear();
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(events(&h, "leftover-freed").is_empty());
    let shown = console(&h, "held\n");
    assert!(
        shown.contains("  hold: the run was started with no hold file")
            && shown.contains("  tick: never; no plain reconcile frees it now"),
        "{shown}"
    );
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(PIPE_GONE)
            && out.contains(&format!(
                "type reconcile {a} attest to free it on your word"
            )),
        "{out}"
    );
    let out = console(&h, &format!("reconcile {a} attest\n{a}\n"));
    assert!(out.contains("recorded it free on your word"), "{out}");
    let evidence = events(&h, "reconcile-evidence")
        .into_iter()
        .rfind(|line| line["id"] == a.to_string())
        .unwrap_or_else(|| panic!("no reconcile-evidence line of {a}"));
    assert_eq!(evidence["evidence"]["kind"], "attested", "{evidence}");
    assert_eq!(evidence["evidence"]["output_free"], true, "{evidence}");
    assert!(evidence["evidence"]["hold_free"].is_null(), "{evidence}");
}

#[test]
fn a_run_an_older_program_left_running_keeps_the_outputs_proof_alone_and_the_tick_frees_it() {
    let mut h = ticking_real();
    child_lives(&h);
    let (a, line) = lost_run(&mut h, |h| {
        older_identity(&output_of(h, h.runner.starts()[0]))
    });
    h.restart();
    for _ in 0..3 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none(), "its child lives");
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.clear();
    }
    until("the tick's free", || meta(&h, a).lock_released_at.is_some());
    let freed = events(&h, "leftover-freed");
    assert_eq!(freed.len(), 1, "{freed:?}");
    assert_eq!(freed[0]["kind"], "restart-group-ended", "{freed:?}");
    assert_eq!(freed[0]["evidence"]["output_free"], true, "{freed:?}");
    assert!(freed[0]["evidence"]["hold_free"].is_null(), "{freed:?}");
    assert_eq!(
        h.slots.state.lock().unwrap().releases.last(),
        Some(&line),
        "by its exact bytes"
    );
}
