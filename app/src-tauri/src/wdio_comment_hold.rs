use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub card: String,
    pub hold: String,
    pub state: String,
}

pub struct CommentHold {
    pub card: String,
    pub id: String,
    pub legacy: bool,
    deadline: Instant,
    terminal: Option<&'static str>,
    read_observed: bool,
}

impl CommentHold {
    pub fn new(card: String, id: String, legacy: bool) -> Self {
        Self::at(card, id, legacy, Instant::now() + Duration::from_secs(30))
    }

    fn at(card: String, id: String, legacy: bool, deadline: Instant) -> Self {
        Self {
            card,
            id,
            legacy,
            deadline,
            terminal: None,
            read_observed: false,
        }
    }

    pub fn active(&self) -> bool {
        self.terminal.is_none()
    }

    pub fn evidence(&self, state: &str) -> Evidence {
        Evidence {
            card: self.card.clone(),
            hold: self.id.clone(),
            state: state.to_owned(),
        }
    }

    pub fn observe_read(&mut self) -> Option<Evidence> {
        if !self.active() || self.read_observed {
            return None;
        }
        self.read_observed = true;
        Some(self.evidence("read-held"))
    }

    /// A late release cannot relabel a backstop expiry as explicit success.
    pub fn transition(&mut self, explicit: bool) -> Option<Evidence> {
        if !self.active() {
            return None;
        }
        let state = if Instant::now() >= self.deadline {
            "expired"
        } else if explicit {
            "released-by-explicit"
        } else {
            return None;
        };
        self.terminal = Some(state);
        Some(self.evidence(state))
    }
}

#[cfg(test)]
pub fn require_explicit_release(
    events: &[Evidence],
    card: &str,
    hold: &str,
) -> Result<(), &'static str> {
    if events
        .iter()
        .any(|event| event.card != card || event.hold != hold)
    {
        return Err("HOLD_IDENTITY: evidence belongs to another card or hold");
    }
    if events.iter().any(|event| event.state == "expired") {
        return Err("HOLD_EXPIRED: native comment hold reached its backstop");
    }
    if events.len() != 3
        || events[0].state != "armed"
        || events[1].state != "read-held"
        || events[2].state != "released-by-explicit"
    {
        return Err(
            "HOLD_CAUSE: expected native armed, read-held, then released-by-explicit evidence",
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_release_is_accepted_and_terminal() {
        let mut hold = CommentHold::new("card".into(), "hold".into(), false);
        let events = [
            hold.evidence("armed"),
            hold.observe_read().expect("held read"),
            hold.transition(true).expect("explicit transition"),
        ];
        assert!(hold.observe_read().is_none());
        assert_eq!(require_explicit_release(&events, "card", "hold"), Ok(()));
        assert!(hold.transition(true).is_none());
        assert!(hold.transition(false).is_none());
        assert_eq!(
            require_explicit_release(&events, "other", "hold"),
            Err("HOLD_IDENTITY: evidence belongs to another card or hold")
        );
        assert_eq!(
            require_explicit_release(&events, "card", "other"),
            Err("HOLD_IDENTITY: evidence belongs to another card or hold")
        );
        assert_eq!(
            require_explicit_release(&events[..1], "card", "hold"),
            Err("HOLD_CAUSE: expected native armed, read-held, then released-by-explicit evidence")
        );
        let missing_read = [events[0].clone(), events[2].clone()];
        assert!(require_explicit_release(&missing_read, "card", "hold").is_err());
        let overflow = [
            events[0].clone(),
            events[1].clone(),
            events[2].clone(),
            events[2].clone(),
        ];
        assert!(require_explicit_release(&overflow, "card", "hold").is_err());
    }

    #[test]
    fn actual_backstop_transition_is_rejected_and_cleanup_cannot_relabel_it() {
        // This proves only the transition and acceptance predicate, not wall-clock timing or IPC.
        let mut hold = CommentHold::at("card".into(), "hold".into(), false, Instant::now());
        let events = [
            hold.evidence("armed"),
            hold.transition(false).expect("native expiry"),
        ];
        assert_eq!(events[1].state, "expired");
        assert_eq!(
            require_explicit_release(&events, "card", "hold"),
            Err("HOLD_EXPIRED: native comment hold reached its backstop")
        );
        assert!(
            hold.transition(true).is_none(),
            "cleanup must not overwrite expiry"
        );
        let mut late = CommentHold::at("card".into(), "late".into(), false, Instant::now());
        assert_eq!(
            late.transition(true).expect("late release expires").state,
            "expired"
        );
    }
}
