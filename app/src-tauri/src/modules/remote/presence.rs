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
        let live = all.clone();
        drop(all);
        announce(&live);
    }
}

pub(super) fn join(connection: LiveConnection) -> Present {
    let token = connection.connection;
    let mut all = present();
    all.push(connection);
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
}
