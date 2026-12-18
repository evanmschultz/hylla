//! What a requester is shown of the texts a run's record and its notices store.
//!
//! A stored reason reaches a requester only when it is exactly one of the service's fixed texts,
//! or one of them with the fixed unrecorded-end suffix. A reason built from a fixed head and a
//! detail (a dispatch denial, a start's doubt, why the scheduler stopped, what an operator job
//! waited on past its `max_wait_secs`, how many live runs an operator job drained past its
//! `max_drain_secs`) keeps its detail only in a record that carries [`TEXTS`]: an older service
//! stored paths there. Every other reason shows as a fixed text built from the
//! run's state. An ended notice's body is built from the
//! run's number, holder, state, exit code and that shown reason, never read from the notices file.
//! A notice shown to a principal with a grant names the session and card stored with it, which are
//! its run's submitting session and its grant's card. A notice of an operator's run names the
//! operator's current assignment. A lane's notice names the session and card this service stored
//! when it wrote it: the owner of the lane's branch at that moment, or an operator's session; one
//! an older service wrote names the lane's folder on `lane_notice_card`.

use super::{
    ADMISSION_FAILED, ALL_SLOTS_LOST, CANCELLED, CANCELLED_BY_OPERATOR, CANCELLED_QUEUED,
    DISPATCH_REFUSED, DROPPED, END_UNRECORDED, LOST_START, OVER_BOUND, QUIT_DRAINING, QUIT_FORCED,
    SCHEDULER_DOWN, SPAWN_NOT_ATTEMPTED, START_FAILED,
    lost_slots::{CLAIMS_UNREAD, LIGHT_LOST, OTHERS_PAST_LIMIT, OTHERS_PAST_LIMIT_HELD},
};
use crate::heavy_queue::command_runner;
use crate::heavy_queue::config::Config;
use crate::heavy_queue::fixture_runner as fixture;
use crate::heavy_queue::identity::Principal;
use crate::heavy_queue::operator_job;
use crate::heavy_queue::outbox::{EndShown, EventKind, Record, body_of};
use crate::heavy_queue::protocol::RunRow;
use crate::heavy_queue::store::{self, Meta, State, Store, TEXTS};

/// Where a reason not shown in full sends its reader.
pub(super) const DETAIL: &str = "the operator's audit log has the detail";

/// Every reason the service stores that is a whole fixed text.
const FIXED: [&str; 45] = [
    ADMISSION_FAILED,
    ALL_SLOTS_LOST,
    CLAIMS_UNREAD,
    LIGHT_LOST,
    OTHERS_PAST_LIMIT,
    OTHERS_PAST_LIMIT_HELD,
    CANCELLED,
    CANCELLED_BY_OPERATOR,
    CANCELLED_QUEUED,
    DROPPED,
    END_UNRECORDED,
    LOST_START,
    OVER_BOUND,
    QUIT_DRAINING,
    QUIT_FORCED,
    SCHEDULER_DOWN,
    SPAWN_NOT_ATTEMPTED,
    START_FAILED,
    store::RESTARTED,
    store::RESTARTED_ADMITTING,
    fixture::NOT_EXITED,
    fixture::NOT_OUR_CHILD,
    fixture::NO_EOF,
    fixture::GROUP_LIVE,
    fixture::CHILD_UNLOGGED,
    fixture::WATCH_UNCERTAIN,
    fixture::SPAWN_UNRECORDED,
    fixture::CANCELLED,
    fixture::OWNER_FAILED,
    command_runner::OUTPUT_STOPPED,
    command_runner::OUTPUT_STOPPED_KILLED,
    command_runner::RUN_LIMITED,
    command_runner::RUN_LIMIT_KILLED,
    operator_job::ENDED_BY_EXIT_AND_MARKER,
    operator_job::MARKER_STANDS,
    operator_job::OUTPUT_OPEN,
    operator_job::JOB_NOT_STARTED,
    operator_job::JOB_END_UNKNOWN,
    operator_job::STOPPED_AT_CONSOLE,
    operator_job::STOPPED_AT_MAX_SECS,
    operator_job::STOPPED_BY_OPERATOR,
    operator_job::STOPPED_AT_OUTPUT_BOUND,
    operator_job::KILLED_BY_OPERATOR,
    operator_job::JOB_CLEARED,
    operator_job::JOB_CLEARED_BY_OPERATOR,
];

/// `meta`'s row, with the reason its requester may read.
pub(super) fn row(meta: &Meta, now: u64) -> RunRow {
    RunRow::of(meta, reason(meta), now)
}

/// The reason `meta`'s requester is shown, if the run has one.
pub(super) fn reason(meta: &Meta) -> Option<String> {
    let stored = meta.reason.as_deref()?;
    let known = shown(stored, meta.texts >= TEXTS);
    Some(known.unwrap_or_else(|| withheld(meta.state)))
}

/// What a requester is told of `raw`, a reason this service built just now for a run that ended
/// `state`: the same rule as for a reason in a record that carries [`TEXTS`].
pub(super) fn told(state: State, raw: &str) -> String {
    shown(raw, true).unwrap_or_else(|| withheld(state))
}

/// What of `stored` a requester may read, or `None` when nothing of it is known. `checked` says
/// the record carries [`TEXTS`].
fn shown(stored: &str, checked: bool) -> Option<String> {
    if FIXED.contains(&stored) {
        return Some(stored.to_string());
    }
    if let Some(head) = stored
        .strip_suffix(END_UNRECORDED)
        .and_then(|rest| rest.strip_suffix("; "))
    {
        let head = shown(head, checked)?;
        return Some(format!("{head}; {END_UNRECORDED}"));
    }
    let heads = [
        (DISPATCH_REFUSED, ": "),
        (START_FAILED, "; "),
        (SCHEDULER_DOWN, ": "),
        (operator_job::JOB_WAITED_TOO_LONG, ": "),
        (operator_job::JOB_DRAINED_TOO_LONG, ": "),
    ];
    for (head, separator) in heads {
        let Some(detail) = stored
            .strip_prefix(head)
            .and_then(|rest| rest.strip_prefix(separator))
        else {
            continue;
        };
        return Some(if checked && !detail.is_empty() {
            stored.to_string()
        } else if head == START_FAILED {
            START_FAILED.to_string()
        } else {
            format!("{head}: {DETAIL}")
        });
    }
    None
}

/// The fixed text shown in place of a reason nothing of which is known.
fn withheld(state: State) -> String {
    format!("{state}; {DETAIL}")
}

/// Gives each ended notice in `records`, which the outbox built with no end, the end of its run
/// as `principal` may see it: its state, exit code and [`reason`]. Only a finished run of the
/// principal's own holder and session, submitted under a grant of the same authority, whose
/// store epoch gives the notice's own id counts, so a run number used again never lends its end
/// to an older run's notice. A notice whose run is gone or cannot be read keeps the body it has.
pub(super) fn tell_ends(store: &Store, principal: &Principal, records: &mut [Record]) {
    for record in records {
        let event = &mut record.event;
        if event.kind != EventKind::Ended {
            continue;
        }
        let Ok(Some(meta)) = store.meta(event.run) else {
            continue;
        };
        let Some(epoch) = meta.epoch.as_deref() else {
            continue;
        };
        let same = event.id.is_of(epoch, meta.id, EventKind::Ended);
        let ours = meta.holder == principal.holder
            && meta.owned_by(&principal.session_id, principal.grant.as_ref());
        if !(same && ours && meta.state.is_finished()) {
            continue;
        }
        let told = reason(&meta);
        let end = EndShown {
            state: meta.state,
            code: meta.code,
            reason: told.as_deref(),
        };
        event.body = body_of(meta.id, EventKind::Ended, &principal.holder, Some(end));
    }
}

/// Gives the notices in `records` of an operator's runs the operator's assignment in `config`,
/// and a notice an older service wrote, which the outbox shows with an empty session and card
/// since that file is not checked, the assignment of `principal`'s holder ([`Config::assignment`]).
/// A lane's notice this service wrote keeps the address it was stored with: the owner the lane's
/// branch had when the notice was written, or an operator's session. A principal with a grant is
/// handed only notices of runs submitted under a grant of the same authority, which this service
/// addressed to the run's submitting session on the grant's card, so their stored address stands.
pub(super) fn address(config: &Config, principal: &Principal, records: &mut [Record]) {
    if principal.grant.is_some() {
        return;
    }
    let operator = config.operators.contains_key(&principal.holder);
    let assignment = config.assignment(&principal.holder);
    for record in records {
        let event = &mut record.event;
        if operator || event.session.is_empty() {
            (event.session, event.card) = (assignment.session.clone(), assignment.card.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixed_text_shows_as_stored_in_any_record() {
        for text in FIXED {
            assert_eq!(shown(text, false).as_deref(), Some(text));
            assert_eq!(shown(text, true).as_deref(), Some(text));
        }
        let unrecorded = format!("{ADMISSION_FAILED}; {END_UNRECORDED}");
        assert_eq!(shown(&unrecorded, false), Some(unrecorded.clone()));
    }

    #[test]
    fn a_built_reason_keeps_its_detail_only_in_a_checked_record() {
        let denial = format!("{DISPATCH_REFUSED}: a jobs value changed");
        assert_eq!(shown(&denial, true), Some(denial.clone()));
        assert_eq!(
            shown(&denial, false),
            Some(format!("{DISPATCH_REFUSED}: {DETAIL}"))
        );
        let doubt = format!("{START_FAILED}; a doubt");
        assert_eq!(shown(&doubt, true), Some(doubt.clone()));
        assert_eq!(shown(&doubt, false).as_deref(), Some(START_FAILED));
        let gave_up = format!("{}: runs r3 are live", operator_job::JOB_WAITED_TOO_LONG);
        assert_eq!(shown(&gave_up, true), Some(gave_up.clone()));
        assert_eq!(
            shown(&gave_up, false),
            Some(format!("{}: {DETAIL}", operator_job::JOB_WAITED_TOO_LONG))
        );
        let drained = format!("{}: 1", operator_job::JOB_DRAINED_TOO_LONG);
        assert_eq!(shown(&drained, true), Some(drained.clone()));
        assert_eq!(
            shown(&drained, false),
            Some(format!("{}: {DETAIL}", operator_job::JOB_DRAINED_TOO_LONG))
        );
        let stopped = format!("{SCHEDULER_DOWN}: /PATHMARK-9d02/x; {END_UNRECORDED}");
        assert_eq!(
            shown(&stopped, false),
            Some(format!("{SCHEDULER_DOWN}: {DETAIL}; {END_UNRECORDED}"))
        );
    }

    #[test]
    fn an_unknown_reason_is_never_shown_even_in_a_checked_record() {
        for stored in [
            "admission failed: /PATHMARK-9d02/state",
            "spawn failed: CFGMARK-9d02",
            "refused at dispatch",
            "",
        ] {
            assert_eq!(shown(stored, false), None, "{stored}");
            assert_eq!(shown(stored, true), None, "{stored}");
        }
        assert_eq!(withheld(State::Cancelled), format!("cancelled; {DETAIL}"));
    }

    #[test]
    fn a_reason_built_just_now_is_told_by_the_checked_rule() {
        let denial = format!("{DISPATCH_REFUSED}: a jobs value changed");
        assert_eq!(told(State::Cancelled, &denial), denial);
        assert_eq!(
            told(State::Failed, "spawn failed: /PATHMARK-9d02/cargo"),
            format!("failed; {DETAIL}")
        );
    }
}
