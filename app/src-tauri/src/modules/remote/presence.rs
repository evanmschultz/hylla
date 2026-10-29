//! Which phones are on the link right now. Enrolment says who MAY connect and
//! never who IS connected, so neither app could show a connection state
//! without this.

use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

/// One admitted connection, as the pairing panel lists it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveConnection {
    pub connection: u64,
    /// The enrolled device's id; a paired row is matched on it.
    pub device_id: String,
    pub label: String,
}

static PRESENT: LazyLock<Mutex<Vec<LiveConnection>>> = LazyLock::new(Mutex::default);
type Notifier = Box<dyn Fn(&[LiveConnection]) + Send + Sync>;
static NOTIFY: LazyLock<Mutex<Option<Notifier>>> = LazyLock::new(Mutex::default);

fn present() -> MutexGuard<'static, Vec<LiveConnection>> {
    PRESENT.lock().unwrap_or_else(PoisonError::into_inner)
}

fn announce(live: &[LiveConnection]) {
    let notify = NOTIFY.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(fn_) = notify.as_ref() {
        fn_(live);
    }
}

/// Leaves as it drops, so every way a serve loop can return removes the row.
pub(super) struct Present(u64);

impl Drop for Present {
    fn drop(&mut self) {
        let mut all = present();
        all.retain(|c| c.connection != self.0);
        // Under the list's lock, so a phone joining meanwhile never finds the
        // hold let go after it took it.
        if all.is_empty() {
            super::awake::let_nap();
        }
        let live = all.clone();
        drop(all);
        announce(&live);
    }
}

pub(super) fn join(connection: LiveConnection) -> Present {
    let token = connection.connection;
    let mut all = present();
    all.push(connection);
    super::awake::keep_awake();
    let live = all.clone();
    drop(all);
    announce(&live);
    Present(token)
}

pub fn live() -> Vec<LiveConnection> {
    present().clone()
}

/// The host's way of telling its windows; replacing one is how a restart
/// re-points it rather than accumulating dead emitters.
pub fn on_change(notify: Notifier) {
    *NOTIFY.lock().unwrap_or_else(PoisonError::into_inner) = Some(notify);
}

/// No phone and no listener, as a launch finds them.
#[cfg(test)]
pub(super) fn reset() {
    present().clear();
    *NOTIFY.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// Names each of these statics a launch would not find as it is now.
#[cfg(test)]
pub(super) fn touched(found: &mut Vec<&'static str>) {
    if !present().is_empty() {
        found.push("presence::PRESENT");
    }
    if NOTIFY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some()
    {
        found.push("presence::NOTIFY");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn one(connection: u64, label: &str) -> LiveConnection {
        LiveConnection {
            connection,
            device_id: format!("{connection:02x}"),
            label: label.to_owned(),
        }
    }

    #[test]
    fn a_connection_is_listed_while_its_guard_lives_and_every_change_is_announced() {
        let _fresh = super::super::testing::fresh();
        let seen: Arc<Mutex<Vec<usize>>> = Arc::default();
        let into = seen.clone();
        on_change(Box::new(move |live| {
            into.lock().unwrap().push(live.len());
        }));

        let first = join(one(1, "iphone"));
        let both = {
            let _second = join(one(2, "ipad"));
            live()
        };
        let after_second = live();
        drop(first);

        assert_eq!(
            (
                both.iter().map(|c| c.connection).collect::<Vec<_>>(),
                after_second
                    .iter()
                    .map(|c| c.connection)
                    .collect::<Vec<_>>(),
                live(),
                seen.lock().unwrap().clone(),
            ),
            (vec![1, 2], vec![1], Vec::new(), vec![1, 2, 1, 0]),
        );
    }

    /// App Nap throttles a window nobody is looking at, and a phone on the
    /// link is exactly that case. The hold starts with the first phone and
    /// ends with the last, not with each.
    #[test]
    fn the_app_is_kept_awake_while_any_phone_is_on_the_link() {
        let _fresh = super::super::testing::fresh();
        let before = super::super::awake::held();
        let first = join(one(1, "iphone"));
        let one_on = super::super::awake::held();
        let second = join(one(2, "ipad"));
        drop(first);
        let second_still_on = super::super::awake::held();
        drop(second);
        let none_on = super::super::awake::held();

        assert_eq!(
            (before, one_on, second_still_on, none_on),
            (false, true, true, false)
        );
    }
}
