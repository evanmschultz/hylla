//! Replacement journal. Before the commit record the live slots win. After it,
//! the two checked copies win until both live writes are verified. Only then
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
const FORGET: &[u8] = b"forget";
const CLEAN: &[u8] = b"cleanup";

type Result<T> = std::result::Result<T, IdentityError>;

fn checked_key(
    store: &dyn SecretStore,
    name: &str,
    device: &StaticKeypair,
    policy: AccessPolicy,
) -> Result<()> {
    // Both destinations are deleted before add. A successful add followed
    // by an existence check proves presence without asking for secret data.
    store.write(name, device.private(), policy)?;
    if !store.exists(name)? {
        return Err(IdentityError::ReadBack);
    }
    Ok(())
}

fn checked(store: &dyn SecretStore, name: &str, bytes: &[u8]) -> Result<()> {
    store.write(name, bytes, PUBLIC)?;
    if store.read(name)?.as_deref() != Some(bytes) {
        return Err(IdentityError::ReadBack);
    }
    Ok(())
}

pub(super) fn discard(store: &dyn SecretStore) -> Result<()> {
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
        checked_key(store, KEY, &device, policy)?;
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
        // Removing the passcode during the wait can remove the pending key.
        // Do not commit a journal that cannot be replayed.
        if !store.exists(KEY)? {
            return Err(IdentityError::ReadBack);
        }
        checked(store, PIN, pin)
    }

    pub fn promote(&self, store: &dyn SecretStore, pin: &[u8]) -> Result<()> {
        checked(store, MARK, &marker(self.policy.record(), &self.old))?;
        self.install(store, pin)
    }

    fn install(&self, store: &dyn SecretStore, pin: &[u8]) -> Result<()> {
        // Updates preserve the existing policy. Always add from scratch.
        for slot in SLOTS {
            store.delete(slot)?;
        }
        checked_key(store, ACCOUNT, &self.device, self.policy)?;
        checked(store, PROTECTION_ACCOUNT, self.policy.record())?;
        checked(store, PIN_ACCOUNT, pin)?;
        checked(store, MARK, &marker(CLEAN, &self.old))?;
        discard(store)
    }
}

/// Atomically supersede any promotion, even an unreadable one. Simply
/// deleting its marker could expose a new live key beside the old pin.
pub(super) fn erase(store: &dyn SecretStore) -> Result<()> {
    store.write(MARK, FORGET, PUBLIC)?;
    finish_erase(store)
}

fn finish_erase(store: &dyn SecretStore) -> Result<()> {
    discard(store)?;
    store.delete(PIN_ACCOUNT)?;
    super::forget(store)?;
    cleaned(store)
}

/// A protected replay never starts from status. Only the explicit unlock
/// supplies the private key, from its blocking worker, and gets it for cache.
pub(super) fn reconcile(
    store: &dyn SecretStore,
    unlock: Option<AccessPolicy>,
) -> Result<(Option<Vec<u8>>, Option<StaticKeypair>)> {
    let Some(record) = store.read(MARK)? else {
        discard(store)?;
        return Ok((None, None));
    };
    if record == FORGET {
        finish_erase(store)?;
        return Ok((None, None));
    }
    let split = record
        .iter()
        .position(|b| *b == 0)
        .ok_or(IdentityError::ReadBack)?;
    let state = &record[..split];
    let old = record[split + 1..].to_vec();
    crate::link_commands::decode_pin(&old).map_err(|_| IdentityError::ReadBack)?;
    if state == CLEAN {
        discard(store)?;
        return Ok((Some(old), None));
    }
    let policy = AccessPolicy::ALL
        .into_iter()
        .find(|p| p.record() == state)
        .ok_or(IdentityError::ReadBack)?;
    if policy.requires_user() && unlock.is_none() {
        return Err(IdentityError::UnlockRequired);
    }
    let pin = store.read(PIN)?.ok_or(IdentityError::ReadBack)?;
    crate::link_commands::decode_pin(&pin).map_err(|_| IdentityError::ReadBack)?;
    let read = if policy.requires_user() {
        store.read(KEY)?
    } else {
        store.read_unprotected(KEY)?
    };
    let bytes = super::PrivateBytes(read.ok_or(IdentityError::ReadBack)?);
    let attempt = Replacement {
        device: decode(&bytes.0)?,
        policy,
        old,
    };
    attempt.install(store, &pin)?;
    Ok((
        Some(attempt.old),
        (policy.requires_user() && unlock == Some(policy)).then_some(attempt.device),
    ))
}

pub(super) fn cleaned(store: &dyn SecretStore) -> Result<()> {
    store.delete(MARK)
}
