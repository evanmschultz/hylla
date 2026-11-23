//! What one heavy queue service owns in its state folder: the run store and the notice outbox,
//! opened together.
//!
//! [`open`] is the only way to open either. [`Store::open`] needs an [`OpenKey`], which only
//! this module can make, and [`Outbox::open`] needs proof that a live store holds `serve.lock`.
//! [`open`] takes the store's `serve.lock` first and the outbox's `outbox.lock` second, always in
//! that order, so two services racing for one folder cannot each end up with half of it. The
//! store's recovery runs only once both locks are held, so an open that fails changes no run.

use std::path::Path;

use anyhow::Result;

use super::outbox::Outbox;
use super::store::{Leftover, Store};

/// Proof that a store is opened through [`open`]; its private field keeps anyone else from
/// making one.
pub struct OpenKey(());

#[cfg(test)]
impl OpenKey {
    /// For a test of the store alone.
    pub(crate) fn for_tests() -> Self {
        Self(())
    }
}

/// The store and outbox of one state folder, both locked for as long as they live.
pub struct Owned {
    pub store: Store,
    pub outbox: Outbox,
    /// The runs the store's recovery found that may still hold a slot or a process.
    pub leftovers: Vec<Leftover>,
    /// Why a damaged store epoch file was replaced with a new epoch.
    pub replaced_epoch: Option<String>,
}

/// Takes `serve.lock`, then the outbox (taking `outbox.lock`), then recovers what a previous
/// service left. When the outbox cannot open, the store drops with its lock before any recovery,
/// so a failed open holds nothing and changes no run.
pub fn open(state_dir: &Path, now: u64) -> Result<Owned> {
    let locked = Store::open(OpenKey(()), state_dir)?;
    let outbox = Outbox::open(locked.held(), now)?;
    let replaced_epoch = locked.replaced_epoch().map(str::to_string);
    let (store, leftovers) = locked.recover(now)?;
    Ok(Owned {
        store,
        outbox,
        leftovers,
        replaced_epoch,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;
    use std::thread;
    use std::time::{Duration, Instant};

    use tempfile::TempDir;

    use super::*;
    use crate::heavy_queue::store::{RunSpec, Submitted};

    const T0: u64 = 1_000_000;

    /// What the store and the outbox say when another value holds their lock.
    const HELD: &str = "another heavy queue service holds";

    /// What `open` makes once the store's and the outbox's locks are free. Both locks unlock
    /// before they close, so a copy of their descriptor in a forked child does not keep them held,
    /// and a value dropped on the caller's own thread frees them at once. A holder on another
    /// thread can still hold them for a moment: a stopped service's connection threads may keep
    /// its store or its outbox after the stop returns, as the admission tests' `serve` meets. A
    /// failed unlock leaves the close to free the lock, and then a forked copy holds it until its
    /// exec. The open is tried again only on the refusal of a held lock; any other error panics,
    /// prefixed with `what`.
    pub(crate) fn once_free<T>(what: &str, mut open: impl FnMut() -> Result<T>) -> T {
        let patience = Instant::now() + Duration::from_secs(10);
        loop {
            match open() {
                Ok(value) => return value,
                Err(e) if format!("{e:#}").contains(HELD) && Instant::now() < patience => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("{what}: {e:#}"),
            }
        }
    }

    fn error(result: Result<Owned>) -> String {
        match result {
            Ok(_) => panic!("the open succeeded"),
            Err(e) => format!("{e:#}"),
        }
    }

    fn recorded_state(dir: &TempDir, run: &str) -> String {
        let meta = dir.path().join("runs").join(run).join("meta.json");
        let meta: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(meta).unwrap()).unwrap();
        meta["state"].as_str().unwrap().to_string()
    }

    #[test]
    fn a_second_open_fails_on_the_store_lock_while_the_first_lives() {
        let dir = TempDir::new().unwrap();
        let first = open(dir.path(), T0).unwrap();
        let err = error(open(dir.path(), T0));
        assert!(err.contains("serve.lock"), "{err}");
        assert_eq!(first.outbox.epoch(), first.store.epoch());
        drop(first);
        once_free("the folder did not open again", || open(dir.path(), T0));
    }

    #[test]
    fn an_outbox_that_cannot_open_leaves_the_store_unlocked_and_every_run_as_it_was() {
        let dir = TempDir::new().unwrap();
        let Owned { mut store, .. } = open(dir.path(), T0).unwrap();
        let spec = RunSpec {
            holder: "ada".into(),
            key: "k1".into(),
            session: "ada-requester".into(),
            grant: None,
            request_hash: "h1".into(),
            checkout: "/repo/lanes/wt-ada".into(),
            argv: vec!["cargo".into(), "test".into()],
            env_keys: Vec::new(),
        };
        let Submitted::New(id) = store.submit(&spec, T0).unwrap() else {
            panic!("expected a new run");
        };
        drop(store);

        let locked = Store::open(OpenKey(()), dir.path()).unwrap();
        let stray = once_free("the stray outbox did not open", || {
            Outbox::open(locked.held(), T0)
        });
        drop(locked);
        let err = error(open(dir.path(), T0));
        assert!(err.contains("outbox.lock"), "{err}");
        // The queued run would be cancelled by a recovery; the failed open ran none.
        assert_eq!(recorded_state(&dir, &id.to_string()), "queued");
        // The store lock came first and went with the failed open.
        drop(Store::open(OpenKey(()), dir.path()).unwrap());
        drop(stray);
        once_free("the folder did not open again", || open(dir.path(), T0));
        assert_eq!(recorded_state(&dir, &id.to_string()), "cancelled");
    }
}
