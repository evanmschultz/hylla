//! The end of an agent's terminal ends the agent's record and frees its name, through a real
//! session daemon served in this process with the core's hook, as [`crate::launch_ask`] serves
//! it.
//!
//! Each launch's typed line runs the stand-in `hylla`, which never marks its record living, so
//! the check marks it living itself, as `hylla launch` does once its program starts. Closing the
//! tab ends its shell; that is the end of the terminal the daemon reports.

use std::thread;
use std::time::Instant;

use hylla_sessions::{AgentLaunchAnswer, dismiss};
use hylla_settings::{AgentRecord, AgentState, ShortId};

use crate::launch_ask::{BOUND, CALL, GRACE, LOOK_GAP, NAME, Rig, TYPE_NAME};

/// The second agent's name, whose terminal stays open.
const OTHER: &str = "b-bob";

/// Launches an agent named `name` and gives its short id and its terminal session.
fn launched(rig: &Rig, name: &str) -> (String, String) {
    let answer = rig.ask_hosted(&rig.ask(TYPE_NAME, name));
    let AgentLaunchAnswer::Typed {
        short_id, session, ..
    } = answer
    else {
        panic!("the launch of {name} was not typed: {answer:?}");
    };
    (short_id, session)
}

/// Marks the record `short_id` living, as `hylla launch` does once its program starts.
fn mark_living(rig: &Rig, short_id: &str) {
    let settings = rig.settings.clone().expect("a seeded database");
    let short_id = ShortId::parse(short_id).expect("a short id");
    rig.block(async move { settings.agent_record_mark_living(&short_id).await })
        .expect("mark the record living");
}

/// The record `short_id` once it is ended.
fn ended_within_bound(rig: &Rig, short_id: &str) -> AgentRecord {
    let deadline = Instant::now() + BOUND;
    loop {
        let record = rig.record(short_id).expect("the record");
        if record.state == AgentState::Ended {
            return record;
        }
        assert!(
            Instant::now() < deadline,
            "the record of the ended terminal was not ended within {BOUND:?}: {record:?}"
        );
        thread::sleep(LOOK_GAP);
    }
}

/// It fails when the end of an agent's terminal leaves its record living, or holding its name,
/// so the name cannot be drawn again; or when it ends the record of another agent whose terminal
/// still runs.
#[test]
fn the_end_of_an_agents_terminal_ends_its_record_and_frees_its_name() {
    let rig = Rig::new(true);
    let (first, first_session) = launched(&rig, NAME);
    let (second, _) = launched(&rig, OTHER);
    mark_living(&rig, &first);
    mark_living(&rig, &second);

    dismiss(&rig.socket, &first_session, GRACE, CALL).expect("close the first agent's tab");

    let ended = ended_within_bound(&rig, &first);
    assert!(
        !ended.holds_name,
        "the ended record holds its name: {ended:?}"
    );
    assert!(ended.ended_at.is_some(), "no end time: {ended:?}");

    let other = rig.record(&second).expect("the second record");
    assert_eq!(other.state, AgentState::Living, "{other:?}");
    assert!(other.holds_name, "{other:?}");

    let (again, _) = launched(&rig, NAME);
    assert_ne!(again, first, "the new launch is a new record");
}
