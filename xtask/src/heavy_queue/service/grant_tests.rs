//! A lane has no grant: its run is never asked about one, so a grant check that would refuse
//! every grant starts the run as usual. Grants bind operators' credentials only.

use super::admission_tests::Harness;
use super::*;
use crate::heavy_queue::identity::{GrantRef, Refused};

/// Refuses every grant, recording each ask.
#[derive(Default)]
struct RefuseAll {
    asked: Mutex<Vec<(String, GrantRef)>>,
}

impl GrantCheck for RefuseAll {
    fn holds(&self, session_id: &str, grant: &GrantRef) -> std::result::Result<(), Refused> {
        self.asked
            .lock()
            .unwrap()
            .push((session_id.to_string(), grant.clone()));
        Err(Refused("every grant is refused here".into()))
    }
}

#[test]
fn a_lane_run_is_never_asked_about_a_grant() {
    let grants = Arc::new(RefuseAll::default());
    let check = Arc::clone(&grants) as Arc<dyn GrantCheck>;
    let h = Harness::start_with_grants(&["ada"], check, |_| None);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    let asked = grants.asked.lock().unwrap().clone();
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
}
