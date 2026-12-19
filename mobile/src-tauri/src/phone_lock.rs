//! The phone's lock: Face ID, Touch ID or the device passcode standing in front of the device key,
//! so a phone in someone else's hand cannot reach the desktop. It guards the FIRST unlock of a
//! launch and nothing else — the phone's own screen lock is what guards the phone afterwards.
//! The declaration lives in the phone store and is parsed natively; one that is missing or invalid
//! leaves the phone LOCKED and says in plain words which setting is wrong, so an unreadable
//! declaration can never open the link.

use std::sync::{Arc, Mutex, MutexGuard};

use hylla_remote_link::handshake::StaticKeypair;
use serde_json::Value;
use tauri::State;

use crate::link_identity::{self, IdentityError, SecretStore, Secrets};

/// Phone store file the declaration lives in, shared with the webview's `LazyStore`.
pub const STORE: &str = "hylla-mobile.json";

pub const KEY_ENABLED: &str = "lock.enabled";
pub const KEY_KEYCHAIN_POLICY: &str = "lock.keychain_policy";

/// Every key the declaration requires, in the order a failure is reported.
pub const KEYS: [&str; 2] = [KEY_ENABLED, KEY_KEYCHAIN_POLICY];

/// The shipped default definition, written into the store only when it holds none of [`KEYS`];
/// from then on the store's copy is the user's to edit.
pub const SHIPPED_DEFAULT: &str = include_str!("../defaults/phone-lock.json");

/// What the Keychain demands before the device key can be read. Both methods take the passcode,
/// so a failed or absent Face ID never locks the owner out: no biometric-only method is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeychainPolicy {
    /// Face ID or Touch ID when enrolled, the device passcode whenever biometry fails or is not
    /// set up; survives biometric re-enrolment.
    UserPresence,
    /// The device passcode only, for an owner who never wants Face ID or Touch ID.
    DevicePasscode,
}

impl KeychainPolicy {
    /// The unlock method as the owner knows it.
    pub fn words(self) -> &'static str {
        match self {
            Self::UserPresence => "Face ID or passcode",
            Self::DevicePasscode => "Passcode only",
        }
    }
}

/// The stored value for each unlock method. The parser reads only this table, so a test ranging
/// over it covers every value the store can hold.
pub const KEYCHAIN_POLICY_VALUES: [(&str, KeychainPolicy); 2] = [
    ("user-presence", KeychainPolicy::UserPresence),
    ("device-passcode", KeychainPolicy::DevicePasscode),
];

/// Stored values of unlock methods no longer offered, with the words the owner knew them by. A
/// store holding one is refused for the launch that finds it and rewritten to the shipped default
/// by [`retire`], so the owner is told once and the next launch unlocks.
pub const RETIRED_KEYCHAIN_POLICY_VALUES: [(&str, &str); 1] =
    [("biometry-current-set", "Face ID only")];

/// What an invalid unlock method must be instead, in the owner's words.
const KEYCHAIN_POLICY_EXPECTED: &str = "Face ID or passcode, or Passcode only";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockDeclaration {
    pub enabled: bool,
    pub keychain_policy: KeychainPolicy,
}

/// Carries the key for code; its text names the setting in plain words, because the lock screen
/// shows it as it is and a store key is nothing a reader can act on. Never echoes the stored value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockDeclarationError {
    Missing {
        key: &'static str,
    },
    Invalid {
        key: &'static str,
        expected: &'static str,
    },
    /// An unlock method Hylla no longer offers; [`retire`] moves the store to `now` for the next
    /// launch.
    Retired {
        key: &'static str,
        was: &'static str,
        now: &'static str,
    },
}

impl LockDeclarationError {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Missing { key } | Self::Invalid { key, .. } | Self::Retired { key, .. } => key,
        }
    }
}

/// The words the lock screen uses for a key. A key with no words of its own still reads as plain
/// words, never as itself.
fn setting_words(key: &str) -> &'static str {
    match key {
        KEY_ENABLED => "its on/off setting",
        KEY_KEYCHAIN_POLICY => "its unlock method",
        _ => "one of its settings",
    }
}

impl std::fmt::Display for LockDeclarationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing { key } => write!(
                f,
                "The phone lock is not set up: {} is missing. The phone stays locked.",
                setting_words(key)
            ),
            Self::Invalid { key, expected } => write!(
                f,
                "The phone lock is not set up: {} is not valid. It must be {expected}. \
                 The phone stays locked.",
                setting_words(key)
            ),
            Self::Retired { was, now, .. } => write!(
                f,
                "The phone lock changed: {was} is no longer offered, so it now uses {now}. \
                 Close Hylla and open it again to unlock."
            ),
        }
    }
}

impl std::error::Error for LockDeclarationError {}

impl serde::Serialize for LockDeclarationError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl LockDeclaration {
    /// `get` answers one store key. Every key in [`KEYS`] is required, whatever `lock.enabled`
    /// says, so a declaration is either whole or refused.
    pub fn parse(get: impl Fn(&str) -> Option<Value>) -> Result<Self, LockDeclarationError> {
        let field = |key: &'static str| get(key).ok_or(LockDeclarationError::Missing { key });
        let invalid = |key, expected| LockDeclarationError::Invalid { key, expected };

        let enabled = field(KEY_ENABLED)?
            .as_bool()
            .ok_or_else(|| invalid(KEY_ENABLED, "on or off"))?;
        let stored = field(KEY_KEYCHAIN_POLICY)?;
        let keychain_policy = KEYCHAIN_POLICY_VALUES
            .iter()
            .find(|(value, _)| stored.as_str() == Some(value))
            .map(|(_, policy)| *policy)
            .ok_or_else(|| match retired(&stored) {
                Some(was) => LockDeclarationError::Retired {
                    key: KEY_KEYCHAIN_POLICY,
                    was,
                    now: shipped_keychain_policy()
                        .map_or(KEYCHAIN_POLICY_EXPECTED, |(_, p)| p.words()),
                },
                None => invalid(KEY_KEYCHAIN_POLICY, KEYCHAIN_POLICY_EXPECTED),
            })?;
        Ok(Self {
            enabled,
            keychain_policy,
        })
    }

    /// The access policy the device key is written under. Disabling the lock is the only route
    /// to a key readable without the user present.
    pub fn device_key_policy(&self) -> crate::link_identity::AccessPolicy {
        use crate::link_identity::AccessPolicy;
        match (self.enabled, self.keychain_policy) {
            (false, _) => AccessPolicy::DeviceUnlocked,
            (true, KeychainPolicy::UserPresence) => AccessPolicy::UserPresence,
            (true, KeychainPolicy::DevicePasscode) => AccessPolicy::DevicePasscode,
        }
    }
}

/// Entries to write so an empty store carries the shipped default. A store holding ANY lock key
/// is the user's declaration and gets nothing, so a partial one fails loud instead of being
/// completed behind the user's back.
pub fn seed(
    get: impl Fn(&str) -> Option<Value>,
) -> Result<Vec<(&'static str, Value)>, crate::declaration::ShippedDeclarationError> {
    crate::declaration::seed(&KEYS, SHIPPED_DEFAULT, get)
}

/// The owner's words for a retired stored unlock method, or `None` for any other value.
fn retired(stored: &Value) -> Option<&'static str> {
    RETIRED_KEYCHAIN_POLICY_VALUES
        .iter()
        .find(|(value, _)| stored.as_str() == Some(value))
        .map(|(_, words)| *words)
}

/// The shipped default's unlock method, as stored and as parsed.
fn shipped_keychain_policy() -> Option<(Value, KeychainPolicy)> {
    let shipped: Value = serde_json::from_str(SHIPPED_DEFAULT).ok()?;
    let stored = shipped.get(KEY_KEYCHAIN_POLICY)?.clone();
    let policy = KEYCHAIN_POLICY_VALUES
        .iter()
        .find(|(value, _)| stored.as_str() == Some(value))?
        .1;
    Some((stored, policy))
}

/// Entries to write so a store holding a retired unlock method carries the shipped default's
/// method from the next launch on. Every other value, invalid ones included, is the user's and
/// gets nothing. Written AFTER the launch's own parse, so the owner is told before it changes.
pub fn retire(get: impl Fn(&str) -> Option<Value>) -> Vec<(&'static str, Value)> {
    match (get(KEY_KEYCHAIN_POLICY), shipped_keychain_policy()) {
        (Some(stored), Some((default, _))) if retired(&stored).is_some() => {
            vec![(KEY_KEYCHAIN_POLICY, default)]
        }
        _ => Vec::new(),
    }
}

enum Gate {
    Locked,
    /// `None` when nothing is cached — the lock declared off, or the key forgotten — so the key is
    /// read from the Keychain. `Some` always mirrors the Keychain's key; see [`PhoneLock::recache`].
    Unlocked(Option<StaticKeypair>),
}

/// Why a link command was refused before touching the desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Locked,
    /// No usable declaration: the phone cannot be unlocked until the user repairs it.
    Undeclared(LockDeclarationError),
}

/// A failed unlock; the phone stays locked in every case.
#[derive(Debug)]
pub enum UnlockError {
    /// The user dismissed the prompt.
    Cancelled,
    /// Face ID, Touch ID or the passcode did not match.
    AuthFailed,
    /// The Keychain refused to prompt, as it does while the app is not active.
    NotInteractive,
    NotPaired,
    /// A desktop is pinned but the device key is gone; regenerating would orphan the desktop.
    DeviceKeyGone,
    Undeclared(LockDeclarationError),
    Identity(IdentityError),
    /// The blocking read ended without an answer.
    Aborted,
}

impl UnlockError {
    fn kind(&self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::AuthFailed => "auth-failed",
            Self::NotInteractive => "not-interactive",
            Self::NotPaired => "not-paired",
            Self::DeviceKeyGone => "device-key-gone",
            Self::Undeclared(_) => "undeclared",
            Self::Identity(_) => "identity",
            Self::Aborted => "aborted",
        }
    }
}

impl std::fmt::Display for UnlockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("unlock cancelled"),
            Self::AuthFailed => f.write_str("not recognised; the phone stays locked"),
            Self::NotInteractive => {
                f.write_str("the unlock prompt cannot show while the app is in the background")
            }
            Self::NotPaired => f.write_str("no desktop is paired; nothing to unlock"),
            Self::DeviceKeyGone => {
                f.write_str("the device key is gone; forget the desktop and pair again")
            }
            Self::Undeclared(e) => write!(f, "{e}"),
            Self::Identity(e) => write!(f, "{e}"),
            Self::Aborted => f.write_str("the unlock read ended without an answer"),
        }
    }
}

impl std::error::Error for UnlockError {}

/// `{kind, message}`, so the lock screen can tell a dismissed prompt from a failed one.
impl serde::Serialize for UnlockError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut out = s.serialize_struct("UnlockError", 2)?;
        out.serialize_field("kind", self.kind())?;
        out.serialize_field("message", &self.to_string())?;
        out.end()
    }
}

/// Security.framework `SecBase.h` statuses a prompting read ends with; restated because
/// security-framework-sys is not a direct dependency of this shell.
const ERR_SEC_USER_CANCELED: i32 = -128;
const ERR_SEC_AUTH_FAILED: i32 = -25293;
pub(crate) const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;

fn unlock_error(e: IdentityError) -> UnlockError {
    match e {
        IdentityError::Keychain {
            status: ERR_SEC_USER_CANCELED,
        } => UnlockError::Cancelled,
        IdentityError::Keychain {
            status: ERR_SEC_AUTH_FAILED,
        } => UnlockError::AuthFailed,
        IdentityError::Keychain {
            status: ERR_SEC_INTERACTION_NOT_ALLOWED,
        } => UnlockError::NotInteractive,
        other => UnlockError::Identity(other),
    }
}

/// What the webview may know about the lock.
#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct LockState {
    pub locked: bool,
    pub enabled: bool,
}

/// Tauri-managed lock state. Cold start is locked unless the user declared the lock off, and the
/// unlock holds for the life of the launch: leaving the app is ordinary use, not a revocation.
/// An unusable declaration is kept so every refusal can say which setting is wrong.
pub struct PhoneLock {
    declaration: Result<LockDeclaration, LockDeclarationError>,
    gate: Mutex<Gate>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every critical section is a plain assignment; a poisoned one left no half-written state.
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl PhoneLock {
    pub fn new(declaration: Result<LockDeclaration, LockDeclarationError>) -> Self {
        let gate = match &declaration {
            Ok(d) if !d.enabled => Gate::Unlocked(None),
            _ => Gate::Locked,
        };
        Self {
            declaration,
            gate: Mutex::new(gate),
        }
    }

    pub fn is_locked(&self) -> bool {
        matches!(*held(&self.gate), Gate::Locked)
    }

    pub fn declaration(&self) -> Result<&LockDeclaration, &LockDeclarationError> {
        self.declaration.as_ref()
    }

    pub fn state(&self) -> Result<LockState, LockDeclarationError> {
        let declared = self.declaration.as_ref().map_err(Clone::clone)?;
        Ok(LockState {
            locked: self.is_locked(),
            enabled: declared.enabled,
        })
    }

    /// The key a link command may use: the one cached at unlock, or `None` when the lock is
    /// declared off and the key reads without a prompt.
    pub fn unlocked_key(&self) -> Result<Option<StaticKeypair>, Refusal> {
        match &*held(&self.gate) {
            Gate::Unlocked(key) => Ok(key.clone()),
            Gate::Locked => Err(match &self.declaration {
                Ok(_) => Refusal::Locked,
                Err(e) => Refusal::Undeclared(e.clone()),
            }),
        }
    }

    /// Reads the device key through the Keychain, which is where Face ID, Touch ID or the
    /// passcode is asked for, and re-saves it under the declared method when it was saved under
    /// another. The read waits on a person, so it runs on a blocking thread.
    pub async fn unlock(&self, store: Arc<dyn SecretStore>) -> Result<(), UnlockError> {
        let declared = self
            .declaration
            .as_ref()
            .map_err(|e| UnlockError::Undeclared(e.clone()))?;
        if !declared.enabled {
            return Ok(());
        }
        let policy = declared.device_key_policy();
        let read = tauri::async_runtime::spawn_blocking(move || {
            // The pin never prompts, so an unpaired phone is answered without a Face ID sheet.
            if store
                .read(crate::link_commands::PIN_ACCOUNT)
                .map_err(unlock_error)?
                .is_none()
            {
                return Err(UnlockError::NotPaired);
            }
            link_identity::load(store.as_ref(), policy)
                .map_err(unlock_error)?
                .ok_or(UnlockError::DeviceKeyGone)
        })
        .await;
        let key = read.map_err(|_| UnlockError::Aborted)??;
        *held(&self.gate) = Gate::Unlocked(Some(key));
        Ok(())
    }

    /// Replaces the cached key whenever the Keychain's changes, so a resume never presents a key
    /// the desktop has not enrolled. A locked phone caches nothing and stays locked.
    pub fn recache(&self, key: Option<StaticKeypair>) {
        if let Gate::Unlocked(cached) = &mut *held(&self.gate) {
            *cached = key;
        }
    }

    /// Refuses with the declaration's own error, so no device key is ever written under a
    /// policy the user did not declare.
    pub fn device_key_policy(
        &self,
    ) -> Result<crate::link_identity::AccessPolicy, LockDeclarationError> {
        self.declaration
            .as_ref()
            .map(LockDeclaration::device_key_policy)
            .map_err(Clone::clone)
    }
}

#[tauri::command]
pub fn phone_lock_state(lock: State<'_, PhoneLock>) -> Result<LockState, LockDeclarationError> {
    lock.state()
}

/// Shows the system's Face ID, Touch ID or passcode prompt; the link opens only after this.
pub(crate) async fn unlock_pairing(secrets: &Secrets, lock: &PhoneLock) -> Result<(), UnlockError> {
    let declared = lock
        .declaration()
        .map_err(|e| UnlockError::Undeclared(e.clone()))?;
    let (ready, recovered) = secrets
        .unlocking(declared.device_key_policy())
        .await
        .map_err(unlock_error)?;
    if let Some(key) = recovered.filter(|_| declared.enabled && ready.previous().is_some()) {
        *held(&lock.gate) = Gate::Unlocked(Some(key));
        return Ok(());
    }
    lock.unlock(ready.store()).await
}

#[tauri::command]
pub async fn phone_unlock(
    secrets: State<'_, Secrets>,
    lock: State<'_, PhoneLock>,
) -> Result<LockState, UnlockError> {
    unlock_pairing(&secrets, &lock).await?;
    lock.state().map_err(UnlockError::Undeclared)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::json;

    use super::*;

    fn shipped() -> HashMap<String, Value> {
        serde_json::from_str(SHIPPED_DEFAULT).expect("shipped default is a JSON object")
    }

    fn lock_from(entries: &HashMap<String, Value>) -> PhoneLock {
        PhoneLock::new(LockDeclaration::parse(|k| entries.get(k).cloned()))
    }

    /// Plain words for the key, and never the key itself.
    fn names_the_setting(err: &impl std::fmt::Display, key: &str) {
        let text = err.to_string();
        assert!(
            text.contains(setting_words(key)),
            "{text} does not name {key}"
        );
        assert!(!text.contains(key), "{text} shows the raw key {key}");
    }

    #[test]
    fn a_missing_or_invalid_lock_declaration_locks_and_names_the_setting() {
        // Control: the shipped default parses whole under user presence, and a valid enabled
        // declaration still starts locked.
        let base = shipped();
        let lock = lock_from(&base);
        let declared = lock.declaration().expect("shipped default is valid");
        assert_eq!(declared.keychain_policy, KeychainPolicy::UserPresence);
        assert!(lock.is_locked());

        for key in KEYS {
            let mut missing = base.clone();
            missing.remove(key);
            let lock = lock_from(&missing);
            assert!(lock.is_locked(), "missing {key} left the phone unlocked");
            let err = lock.declaration().expect_err("missing key accepted");
            assert_eq!(err, &LockDeclarationError::Missing { key });
            names_the_setting(err, key);
            assert_eq!(lock.device_key_policy().unwrap_err().key(), key);
        }

        let invalid: [(&str, Value); 5] = [
            (KEY_ENABLED, json!("false")),
            (KEY_ENABLED, json!(0)),
            (KEY_KEYCHAIN_POLICY, json!("face-only")),
            (KEY_KEYCHAIN_POLICY, json!(true)),
            (KEY_KEYCHAIN_POLICY, json!("User-Presence")),
        ];
        for (key, value) in invalid {
            // The lock declared OFF is the case an invalid neighbour must not be allowed to open.
            let mut bad = base.clone();
            bad.insert(KEY_ENABLED.into(), json!(false));
            bad.insert(key.into(), value.clone());
            let lock = lock_from(&bad);
            assert!(lock.is_locked(), "{key}={value} left the phone unlocked");
            let err = lock.declaration().expect_err("invalid value accepted");
            assert_eq!(err.key(), key, "{key}={value}");
            assert!(matches!(err, LockDeclarationError::Invalid { .. }));
            names_the_setting(err, key);
        }

        // Only a whole declaration saying `false` starts unlocked.
        let mut off = base.clone();
        off.insert(KEY_ENABLED.into(), json!(false));
        assert!(!lock_from(&off).is_locked());

        // An empty store is seeded with the shipped default; a partial one is left to fail loud.
        let empty = HashMap::<String, Value>::new();
        let seeded: HashMap<String, Value> = seed(|k| empty.get(k).cloned())
            .expect("the shipped default seeds")
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        assert_eq!(seeded, base);
        let mut partial = HashMap::new();
        partial.insert(KEY_ENABLED.to_owned(), json!(false));
        assert!(seed(|k| partial.get(k).cloned())
            .expect("the shipped default seeds")
            .is_empty());
        assert!(lock_from(&partial).is_locked());
    }

    /// The lock screen shows this text as it is (`phone_lock_state` serialises `Display`), and a
    /// raw key is phone copy the reader cannot act on: DL-410's "Broken if".
    #[test]
    fn a_lock_declaration_error_shown_on_the_phone_names_no_raw_key() {
        let base = shipped();
        let mut shown = Vec::new();
        for key in KEYS {
            let mut missing = base.clone();
            missing.remove(key);
            shown.push(lock_from(&missing).state().unwrap_err().to_string());
        }
        for (key, value) in [
            (KEY_ENABLED, json!("false")),
            (KEY_KEYCHAIN_POLICY, json!("face-only")),
        ] {
            let mut bad = base.clone();
            bad.insert(key.into(), value);
            shown.push(lock_from(&bad).state().unwrap_err().to_string());
        }
        assert_eq!(shown.len(), 4);
        // MobileApp.test.tsx renders this exact text on the lock screen.
        assert_eq!(
            shown[0],
            "The phone lock is not set up: its on/off setting is missing. The phone stays locked."
        );
        let raw: Vec<&String> = shown
            .iter()
            .filter(|t| t.contains('`') || t.contains(STORE) || KEYS.iter().any(|k| t.contains(k)))
            .collect();
        assert!(raw.is_empty(), "phone copy names a raw key: {raw:?}");

        // Each key has words of its own, so no two settings read alike and none falls to the
        // generic words.
        let words: Vec<&str> = KEYS.iter().map(|k| setting_words(k)).collect();
        for (key, w) in KEYS.iter().zip(&words) {
            assert_ne!(*w, setting_words("lock.unknown"), "{key} has no words");
        }
        assert_ne!(words[0], words[1]);
    }

    /// Every value the store can hold for a lock setting, found as a whole word in `text`. Stored
    /// values are the store's spelling, not words a reader knows.
    fn stored_values_in(text: &str) -> Vec<String> {
        let stored: Vec<String> = KEYCHAIN_POLICY_VALUES
            .iter()
            .map(|(v, _)| v.to_string())
            .chain(
                RETIRED_KEYCHAIN_POLICY_VALUES
                    .iter()
                    .map(|(v, _)| v.to_string()),
            )
            .chain(["true".into(), "false".into()])
            .chain(shipped().values().map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            }))
            .collect();
        text.split(|c: char| !(c.is_alphanumeric() || c == '-'))
            .filter(|w| stored.iter().any(|s| s.eq_ignore_ascii_case(w)))
            .map(str::to_owned)
            .collect()
    }

    /// The phone shows the error text as it is, so a stored value such as `user-presence` or
    /// `true` would reach the reader as the store's spelling.
    #[test]
    fn a_lock_declaration_error_shown_on_the_phone_echoes_no_stored_value() {
        // Positive control: the check fires on the texts it exists to refuse.
        assert_eq!(
            stored_values_in("must be \"user-presence\" or \"device-passcode\""),
            ["user-presence", "device-passcode"]
        );
        assert_eq!(
            stored_values_in("biometry-current-set is no longer offered"),
            ["biometry-current-set"]
        );
        assert_eq!(
            stored_values_in("must be true or false."),
            ["true", "false"]
        );

        let base = shipped();
        let mut shown = Vec::new();
        for key in KEYS {
            let mut missing = base.clone();
            missing.remove(key);
            shown.push(lock_from(&missing).state().unwrap_err().to_string());
        }
        // Each stored value, and each in the wrong setting, so every invalid text is produced.
        let mut values: Vec<Value> = KEYCHAIN_POLICY_VALUES
            .iter()
            .map(|(v, _)| json!(v))
            .chain(RETIRED_KEYCHAIN_POLICY_VALUES.iter().map(|(v, _)| json!(v)))
            .collect();
        values.extend([
            json!(true),
            json!(false),
            json!("true"),
            json!(1),
            json!(null),
        ]);
        for key in KEYS {
            for value in &values {
                let mut entries = base.clone();
                entries.insert(key.into(), value.clone());
                if let Err(e) = lock_from(&entries).state() {
                    shown.push(e.to_string());
                }
            }
        }
        // Each setting produced an invalid text, and the retired method its own, so the check
        // below saw every kind.
        for key in KEYS {
            assert!(
                shown
                    .iter()
                    .any(|t| t.contains(setting_words(key)) && t.contains("must be")),
                "no invalid text for {key}"
            );
        }
        assert!(
            shown.iter().any(|t| t.contains("no longer offered")),
            "no retired-method text"
        );
        // The unlock route carries the same text.
        let mut missing = base.clone();
        missing.remove(KEY_KEYCHAIN_POLICY);
        let (store, _) = paired_store();
        shown.push(
            block_on(lock_from(&missing).unlock(store))
                .unwrap_err()
                .to_string(),
        );

        let echoed: Vec<(&String, Vec<String>)> = shown
            .iter()
            .map(|t| (t, stored_values_in(t)))
            .filter(|(_, found)| !found.is_empty())
            .collect();
        assert!(
            echoed.is_empty(),
            "phone copy shows a stored value: {echoed:?}"
        );

        let mut bad = base.clone();
        bad.insert(KEY_KEYCHAIN_POLICY.into(), json!("face-only"));
        assert_eq!(
            lock_from(&bad).state().unwrap_err().to_string(),
            "The phone lock is not set up: its unlock method is not valid. It must be Face ID or \
             passcode, or Passcode only. The phone stays locked."
        );
        let mut bad = base.clone();
        bad.insert(KEY_KEYCHAIN_POLICY.into(), json!("biometry-current-set"));
        assert_eq!(
            lock_from(&bad).state().unwrap_err().to_string(),
            "The phone lock changed: Face ID only is no longer offered, so it now uses Face ID or \
             passcode. Close Hylla and open it again to unlock."
        );
        let mut bad = base.clone();
        bad.insert(KEY_ENABLED.into(), json!("false"));
        assert_eq!(
            lock_from(&bad).state().unwrap_err().to_string(),
            "The phone lock is not set up: its on/off setting is not valid. It must be on or off. \
             The phone stays locked."
        );
    }

    /// A phone set to Passcode only must never write its device key under a policy that also
    /// takes Face ID, and no stored value may be refused. The expected rows are written out here
    /// rather than read from the table, so a wrong table row goes red.
    #[test]
    fn every_stored_unlock_method_parses_to_its_policy_and_keychain_access() {
        let expected = [
            (
                "user-presence",
                KeychainPolicy::UserPresence,
                AccessPolicy::UserPresence,
                "Face ID or passcode",
            ),
            (
                "device-passcode",
                KeychainPolicy::DevicePasscode,
                AccessPolicy::DevicePasscode,
                "Passcode only",
            ),
        ];
        // A new stored value needs its access written here before it can ship.
        assert_eq!(
            KEYCHAIN_POLICY_VALUES,
            expected.map(|(value, policy, _, _)| (value, policy))
        );

        let base = shipped();
        for (value, policy, access, words) in expected {
            assert_eq!(policy.words(), words, "{value}");
            assert!(KEYCHAIN_POLICY_EXPECTED.contains(words), "{value}");
            for enabled in [true, false] {
                let mut entries = base.clone();
                entries.insert(KEY_ENABLED.into(), json!(enabled));
                entries.insert(KEY_KEYCHAIN_POLICY.into(), json!(value));
                let lock = lock_from(&entries);
                let declared = lock
                    .declaration()
                    .unwrap_or_else(|e| panic!("{value} refused: {e}"));
                assert_eq!(declared.keychain_policy, policy, "{value}");
                let want = if enabled {
                    access
                } else {
                    AccessPolicy::DeviceUnlocked
                };
                assert_eq!(declared.device_key_policy(), want, "{value} {enabled}");
                assert_eq!(lock.device_key_policy(), Ok(want), "{value} {enabled}");
            }
        }
    }

    use crate::link_commands::PIN_ACCOUNT;
    use crate::link_identity::{AccessPolicy, MemoryStore, StoreOp, ACCOUNT, SLOTS};
    use tauri::async_runtime::block_on;

    /// A paired phone: a pin, and a device key saved under `policy` by this build.
    fn paired_under(policy: AccessPolicy) -> (Arc<MemoryStore>, StaticKeypair) {
        let store = Arc::new(MemoryStore::default());
        store
            .write(PIN_ACCOUNT, b"pin", AccessPolicy::DeviceUnlocked)
            .unwrap();
        let kp = link_identity::load_or_create(store.as_ref(), policy).unwrap();
        (store, kp)
    }

    /// A paired phone under the shipped default, Face ID or passcode.
    fn paired_store() -> (Arc<MemoryStore>, StaticKeypair) {
        paired_under(AccessPolicy::UserPresence)
    }

    fn declared(value: &str) -> PhoneLock {
        let mut entries = shipped();
        entries.insert(KEY_ENABLED.into(), json!(true));
        entries.insert(KEY_KEYCHAIN_POLICY.into(), json!(value));
        lock_from(&entries)
    }

    /// Changing the unlock method moves the device key at the next prompted unlock, in both
    /// directions, and a key an older build saved Face ID only moves too. The key's bytes never
    /// change, and the unlock after that moves nothing.
    #[test]
    fn the_next_unlock_re_saves_the_key_under_the_chosen_method() {
        let cases = [
            (
                "device-passcode",
                AccessPolicy::UserPresence,
                AccessPolicy::DevicePasscode,
            ),
            (
                "user-presence",
                AccessPolicy::DevicePasscode,
                AccessPolicy::UserPresence,
            ),
        ];
        for (value, was, now) in cases {
            let (store, kp) = paired_under(was);
            assert_eq!(store.key_policy(), Some(was), "precondition");

            let lock = declared(value);
            block_on(lock.unlock(store.clone())).unwrap_or_else(|e| panic!("{value}: {e}"));

            assert_eq!(store.key_policy(), Some(now), "{value}");
            assert_eq!(
                store.key().as_deref(),
                Some(&kp.private()[..]),
                "{value}: the device key was replaced"
            );
            let cached = lock.unlocked_key().unwrap().expect("key cached");
            assert_eq!(cached.public(), kp.public(), "{value}");

            let settled = store.ops().len();
            block_on(declared(value).unlock(store.clone())).unwrap();
            assert!(
                !store.ops()[settled..].iter().any(|op| matches!(
                    op,
                    StoreOp::Write(a, _) | StoreOp::Delete(a) if SLOTS.contains(&a.as_str())
                )),
                "{value}: the next unlock moved the key again"
            );
        }

        for (value, now) in [
            ("user-presence", AccessPolicy::UserPresence),
            ("device-passcode", AccessPolicy::DevicePasscode),
        ] {
            let store = Arc::new(MemoryStore::default());
            store
                .write(PIN_ACCOUNT, b"pin", AccessPolicy::DeviceUnlocked)
                .unwrap();
            let kp = StaticKeypair::generate().unwrap();
            store.put_biometry_only(ACCOUNT, kp.private());

            block_on(declared(value).unlock(store.clone())).unwrap();

            assert!(!store.key_is_biometry_only(), "{value}");
            assert_eq!(store.key_policy(), Some(now), "{value}");
            assert_eq!(store.key().as_deref(), Some(&kp.private()[..]));
        }
    }

    /// The key moved under the chosen method but the note of that would not save: the unlock
    /// still opens, because the key is where it belongs.
    #[test]
    fn a_record_that_will_not_save_never_keeps_the_phone_locked() {
        let (store, kp) = paired_under(AccessPolicy::UserPresence);
        store.break_writes_to(Some(link_identity::PROTECTION_ACCOUNT));
        for _ in 0..2 {
            let lock = declared("device-passcode");
            block_on(lock.unlock(store.clone())).expect("the unlock failed on the record");
            let cached = lock.unlocked_key().unwrap().expect("key cached");
            assert_eq!(cached.public(), kp.public());
            assert_eq!(store.key_policy(), Some(AccessPolicy::DevicePasscode));
        }
    }

    /// Face ID, Touch ID or the passcode stands in front of the FIRST read of the device key, and
    /// that unlock then holds: every later link command takes the cached key, so returning to the
    /// foreground reconnects without a second prompt.
    #[test]
    fn one_unlock_prompts_and_then_holds_for_the_launch() {
        let lock = lock_from(&shipped());
        let (store, kp) = paired_store();
        assert!(lock.is_locked(), "cold start was not locked");
        assert_eq!(lock.unlocked_key().err(), Some(Refusal::Locked));
        let before_unlock = store.ops().len();

        block_on(lock.unlock(store.clone())).expect("unlocks");

        assert!(
            store.ops()[before_unlock..]
                .iter()
                .any(|op| matches!(op, StoreOp::Read(a) if a == ACCOUNT)),
            "the unlock skipped the prompting read"
        );
        let after_unlock = store.ops().len();
        for _ in 0..3 {
            let cached = lock
                .unlocked_key()
                .expect("still unlocked")
                .expect("key cached");
            assert_eq!(cached.public(), kp.public());
        }
        assert!(!lock.is_locked());
        assert_eq!(
            store.ops().len(),
            after_unlock,
            "a reconnect went back to the Keychain"
        );

        // Guard: a lock declared off caches no key and never takes the prompting read.
        let mut off = shipped();
        off.insert(KEY_ENABLED.into(), json!(false));
        let off = lock_from(&off);
        let (fresh, _) = paired_store();
        let before = fresh.ops().len();
        assert!(!off.is_locked());
        assert!(off.unlocked_key().expect("open").is_none());
        block_on(off.unlock(fresh.clone())).expect("nothing to unlock");
        assert!(
            !fresh.ops()[before..]
                .iter()
                .any(|op| matches!(op, StoreOp::Read(a) if a == ACCOUNT)),
            "a lock declared off prompted anyway"
        );
    }

    /// Fails every device-key read with one OSStatus, as a prompting Keychain read does.
    struct Faulting {
        inner: MemoryStore,
        status: i32,
    }

    impl SecretStore for Faulting {
        fn exists(&self, account: &str) -> Result<bool, IdentityError> {
            self.inner.exists(account)
        }
        fn read(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
            if account == ACCOUNT {
                return Err(IdentityError::Keychain {
                    status: self.status,
                });
            }
            self.inner.read(account)
        }
        fn read_unprotected(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
            self.inner.read_unprotected(account)
        }
        fn write(
            &self,
            account: &str,
            bytes: &[u8],
            policy: AccessPolicy,
        ) -> Result<(), IdentityError> {
            self.inner.write(account, bytes, policy)
        }
        fn delete(&self, account: &str) -> Result<(), IdentityError> {
            self.inner.delete(account)
        }
    }

    fn faulting(status: i32) -> Arc<Faulting> {
        let inner = MemoryStore::default();
        inner
            .write(PIN_ACCOUNT, b"pin", AccessPolicy::DeviceUnlocked)
            .unwrap();
        let kp = StaticKeypair::generate().unwrap();
        inner
            .write(ACCOUNT, kp.private(), AccessPolicy::UserPresence)
            .unwrap();
        Arc::new(Faulting { inner, status })
    }

    #[test]
    fn unlock_maps_cancel_failure_and_not_interactive_to_typed_errors() {
        // SecBase.h: errSecUserCanceled, errSecAuthFailed, errSecInteractionNotAllowed.
        let cases = [
            (-128, "cancelled"),
            (-25293, "auth-failed"),
            (-25308, "not-interactive"),
        ];
        for (status, kind) in cases {
            let lock = lock_from(&shipped());
            let err = block_on(lock.unlock(faulting(status))).expect_err("fault reported");
            assert!(
                matches!(
                    (status, &err),
                    (-128, UnlockError::Cancelled)
                        | (-25293, UnlockError::AuthFailed)
                        | (-25308, UnlockError::NotInteractive)
                ),
                "{status} mapped to {err:?}"
            );
            assert_eq!(serde_json::to_value(&err).unwrap()["kind"], json!(kind));
            assert!(lock.is_locked(), "{status} unlocked the phone");
        }

        // Control: an OSStatus with no meaning to the lock screen stays whole, never recast.
        let lock = lock_from(&shipped());
        let err = block_on(lock.unlock(faulting(-34018))).expect_err("fault reported");
        assert!(
            matches!(
                err,
                UnlockError::Identity(IdentityError::Keychain { status: -34018 })
            ),
            "{err:?}"
        );
        assert!(lock.is_locked());

        // Guard: a pinned desktop with no device key is reported, never papered over by a new key.
        let gone = Arc::new(MemoryStore::default());
        gone.write(PIN_ACCOUNT, b"pin", AccessPolicy::DeviceUnlocked)
            .unwrap();
        let err = block_on(lock.unlock(gone.clone())).expect_err("missing key reported");
        assert!(matches!(err, UnlockError::DeviceKeyGone), "{err:?}");
        assert_eq!(gone.get(ACCOUNT), None, "a device key was generated");
        assert!(lock.is_locked());

        // Guard: an unpaired phone is answered from the pin, without reading the device key.
        let unpaired = Arc::new(MemoryStore::default());
        let err = block_on(lock.unlock(unpaired.clone())).expect_err("unpaired reported");
        assert!(matches!(err, UnlockError::NotPaired), "{err:?}");
        assert!(!unpaired.ops().iter().any(|op| matches!(
            op,
            StoreOp::Read(a) | StoreOp::ReadUnprotected(a) if a == ACCOUNT
        )));

        // Guard: an undeclared lock refuses naming the setting.
        let mut missing = shipped();
        missing.remove(KEY_KEYCHAIN_POLICY);
        let undeclared = lock_from(&missing);
        let (store, _) = paired_store();
        let err = block_on(undeclared.unlock(store)).expect_err("undeclared refused");
        assert!(matches!(err, UnlockError::Undeclared(_)), "{err:?}");
        names_the_setting(&err, KEY_KEYCHAIN_POLICY);
        assert!(undeclared.is_locked());

        // Control: the success path unlocks with the stored key.
        let (store, kp) = paired_store();
        block_on(lock.unlock(store)).expect("unlocks");
        assert!(!lock.is_locked());
        let cached = lock.unlocked_key().unwrap().unwrap();
        assert_eq!(cached.public(), kp.public());
    }

    /// An old device key saved without protection is moved under the policy the unlock method
    /// declares. A phone set to Passcode only must not end up with a key that Face ID also opens.
    #[test]
    fn unlock_moves_an_unprotected_device_key_under_the_declared_policy() {
        let cases = [
            ("device-passcode", AccessPolicy::DevicePasscode),
            ("user-presence", AccessPolicy::UserPresence),
        ];
        for (value, want) in cases {
            let mut entries = shipped();
            entries.insert(KEY_ENABLED.into(), json!(true));
            entries.insert(KEY_KEYCHAIN_POLICY.into(), json!(value));
            let lock = lock_from(&entries);

            let store = Arc::new(MemoryStore::default());
            let kp = StaticKeypair::generate().unwrap();
            store
                .write(PIN_ACCOUNT, b"pin", AccessPolicy::DeviceUnlocked)
                .unwrap();
            store
                .write(ACCOUNT, kp.private(), AccessPolicy::DeviceUnlocked)
                .unwrap();
            // Precondition: the key starts unprotected, so the unlock has something to move.
            assert_eq!(
                store.policy(ACCOUNT),
                Some(AccessPolicy::DeviceUnlocked),
                "{value}"
            );

            block_on(lock.unlock(store.clone())).unwrap_or_else(|e| panic!("{value}: {e}"));

            assert_eq!(store.key_policy(), Some(want), "{value}");
            assert_eq!(
                store.key().as_deref(),
                Some(&kp.private()[..]),
                "{value}: the device key was replaced"
            );
            let cached = lock.unlocked_key().unwrap().expect("key cached");
            assert_eq!(cached.public(), kp.public(), "{value}");
        }
    }

    /// Face ID only is no longer offered. A store still holding it must not open the link under
    /// a method the owner never saw, and must not lock them out for good either: the launch that
    /// finds it says so in plain words, and the next launch uses the shipped default.
    #[test]
    fn a_retired_unlock_method_is_refused_once_and_moved_to_the_shipped_default() {
        let base = shipped();
        let (default_value, default_policy) =
            shipped_keychain_policy().expect("shipped default declares an unlock method");
        assert_eq!(default_policy, KeychainPolicy::UserPresence);

        for (retired_value, _) in RETIRED_KEYCHAIN_POLICY_VALUES {
            for enabled in [true, false] {
                let mut entries = base.clone();
                entries.insert(KEY_ENABLED.into(), json!(enabled));
                entries.insert(KEY_KEYCHAIN_POLICY.into(), json!(retired_value));
                let lock = lock_from(&entries);

                // This launch: locked, even with the lock declared off, and no key policy to
                // write under.
                assert!(lock.is_locked(), "{retired_value} {enabled} left it open");
                let err = lock.declaration().expect_err("retired value accepted");
                assert!(
                    matches!(err, LockDeclarationError::Retired { .. }),
                    "{err:?}"
                );
                assert_eq!(err.key(), KEY_KEYCHAIN_POLICY);
                assert!(lock.device_key_policy().is_err());
                let text = err.to_string();
                assert!(text.contains(default_policy.words()), "{text}");
                assert!(!text.contains(KEY_KEYCHAIN_POLICY), "{text}");
                assert!(!text.contains(retired_value), "{text}");
                let (store, _) = paired_store();
                let before = store.ops().len();
                let refused = block_on(lock.unlock(store.clone())).expect_err("unlock refused");
                assert!(matches!(refused, UnlockError::Undeclared(_)), "{refused:?}");
                assert_eq!(
                    store.ops().len(),
                    before,
                    "a retired method read the Keychain"
                );

                // The next launch: only the unlock method moves, to the shipped default.
                let moved = retire(|k| entries.get(k).cloned());
                assert_eq!(moved, vec![(KEY_KEYCHAIN_POLICY, default_value.clone())]);
                for (k, v) in moved {
                    entries.insert(k.into(), v);
                }
                let next = lock_from(&entries);
                let declared = next.declaration().expect("next launch parses");
                assert_eq!(declared.keychain_policy, KeychainPolicy::UserPresence);
                assert_eq!(declared.enabled, enabled, "the on/off setting moved");
                assert!(
                    retire(|k| entries.get(k).cloned()).is_empty(),
                    "moved twice"
                );
            }
        }

        // Guard: every value that is not retired is the user's, and retire leaves it alone.
        let mut kept: Vec<Option<Value>> = KEYCHAIN_POLICY_VALUES
            .iter()
            .map(|(v, _)| Some(json!(v)))
            .collect();
        kept.extend([
            Some(json!("face-only")),
            Some(json!("Biometry-Current-Set")),
            Some(json!(true)),
            None,
        ]);
        for value in kept {
            let mut entries = base.clone();
            entries.remove(KEY_KEYCHAIN_POLICY);
            if let Some(v) = &value {
                entries.insert(KEY_KEYCHAIN_POLICY.into(), v.clone());
            }
            assert!(
                retire(|k| entries.get(k).cloned()).is_empty(),
                "{value:?} was rewritten"
            );
        }
    }
}
