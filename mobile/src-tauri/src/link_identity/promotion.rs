//! Replacement journal. Before the commit record the live slots win. After it,
//! the two checked copies win until both live writes have read back. Only then
//! can we discard staging. Cleanup survives a webview or process restart too.
use super::{
    decode, AccessPolicy, IdentityError, SecretStore, StaticKeypair, ACCOUNT, PROTECTION_ACCOUNT,
    SLOTS,
};
use crate::link_commands::PIN_ACCOUNT;

const KEY: &str = "device-static-pending";
const PIN: &str = "desktop-pending";
const MARK: &str = "pair-promote";
const PUBLIC: AccessPolicy = AccessPolicy::DeviceUnlocked;
const CLEAN: &[u8] = b"cleanup";

type Result<T> = std::result::Result<T, IdentityError>;

fn checked(store: &dyn SecretStore, name: &str, bytes: &[u8], policy: AccessPolicy) -> Result<()> {
    store.write(name, bytes, policy)?;
    if store.read(name)?.as_deref() != Some(bytes) {
        return Err(IdentityError::ReadBack);
    }
    Ok(())
}

fn discard(store: &dyn SecretStore) -> Result<()> {
    store.delete(KEY)?;
    store.delete(PIN)
}

// The marker is a policy record (or `cleanup`), NUL, then the old public
// pin. The old pin identifies even an unlisted board after an interrupted swap.
fn marker(state: &[u8], old: &[u8]) -> Vec<u8> {
    [state, &[0], old].concat()
}

/// A single attempt owns the pending accounts. A failed marker write may
/// have landed: only reconciliation, never an error handler, discards them.
pub(crate) struct Replacement {
    pub device: StaticKeypair,
    policy: AccessPolicy,
    old: Vec<u8>,
}

impl Replacement {
    pub fn begin(store: &dyn SecretStore, policy: AccessPolicy, old: Vec<u8>) -> Result<Self> {
        let device = StaticKeypair::generate().map_err(IdentityError::Crypto)?;
        checked(store, KEY, device.private(), policy)?;
        Ok(Self {
            device,
            policy,
            old,
        })
    }

    pub fn previous(&self) -> &[u8] {
        &self.old
    }

    pub fn stage(&self, store: &dyn SecretStore, pin: &[u8]) -> Result<()> {
        checked(store, PIN, pin, PUBLIC)
    }

    pub fn promote(&self, store: &dyn SecretStore) -> Result<()> {
        checked(
            store,
            MARK,
            &marker(self.policy.record(), &self.old),
            PUBLIC,
        )?;
        reconcile(store).map(|_| ())
    }
}

/// Never expose a partially copied pair. Errors leave the journal in place
/// for the next reader. Replay always starts from the same two checked items.
pub(crate) fn reconcile(store: &dyn SecretStore) -> Result<Option<Vec<u8>>> {
    let Some(record) = store.read(MARK)? else {
        discard(store)?;
        return Ok(None);
    };
    let split = record
        .iter()
        .position(|b| *b == 0)
        .ok_or(IdentityError::ReadBack)?;
    let state = &record[..split];
    let old = &record[split + 1..];
    if state != CLEAN {
        let policy = AccessPolicy::ALL
            .into_iter()
            .find(|p| p.record() == state)
            .ok_or(IdentityError::ReadBack)?;
        let device = decode(&store.read(KEY)?.ok_or(IdentityError::ReadBack)?)?;
        let pin = store.read(PIN)?.ok_or(IdentityError::ReadBack)?;
        // Updates preserve an existing item's policy. Add from scratch, even
        // if a previous build left the key in the alternate policy-move slot.
        for slot in SLOTS {
            store.delete(slot)?;
        }
        checked(store, ACCOUNT, device.private(), policy)?;
        checked(store, PROTECTION_ACCOUNT, policy.record(), PUBLIC)?;
        checked(store, PIN_ACCOUNT, &pin, PUBLIC)?;
        checked(store, MARK, &marker(CLEAN, old), PUBLIC)?;
    }
    discard(store)?;
    Ok(Some(old.to_vec()))
}

/// Only after the page has finished ending the old pairing.
pub(crate) fn cleaned(store: &dyn SecretStore) -> Result<()> {
    store.delete(MARK)
}
