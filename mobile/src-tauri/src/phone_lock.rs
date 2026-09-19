//! The phone's lock: a user declaration in the phone store, parsed natively. A declaration that is
//! missing or invalid leaves the phone LOCKED and names the offending key; nothing here guesses a
//! value, so an unreadable declaration can never open the link to the desktop.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use hylla_remote_link::handshake::StaticKeypair;
use serde_json::Value;
use tauri::State;

use crate::link_identity::{self, IdentityError, SecretStore, Secrets};

/// Phone store file the declaration lives in, shared with the webview's `LazyStore`.
pub const STORE: &str = "hylla-mobile.json";

pub const KEY_ENABLED: &str = "lock.enabled";
pub const KEY_AFTER_BACKGROUND_SECS: &str = "lock.after_background_secs";
pub const KEY_KEYCHAIN_POLICY: &str = "lock.keychain_policy";
pub const KEY_ON_LOCK_LINK: &str = "lock.on_lock_link";

/// Every key the declaration requires, in the order a failure is reported.
pub const KEYS: [&str; 4] = [
    KEY_ENABLED,
    KEY_AFTER_BACKGROUND_SECS,
    KEY_KEYCHAIN_POLICY,
    KEY_ON_LOCK_LINK,
];

/// The shipped default definition, written into the store only when it holds none of [`KEYS`];
/// from then on the store's copy is the user's to edit.
pub const SHIPPED_DEFAULT: &str = include_str!("../defaults/phone-lock.json");

/// What the Keychain demands before the device key can be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeychainPolicy {
    /// Face ID, Touch ID or the device passcode; survives biometric re-enrolment.
    UserPresence,
    /// The biometrics enrolled at write time only; re-enrolment destroys the key.
    BiometryCurrentSet,
}

/// What happens to a live desktop link when the phone locks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnLockLink {
    Close,
    Keep,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockDeclaration {
    pub enabled: bool,
    pub after_background_secs: u32,
    pub keychain_policy: KeychainPolicy,
    pub on_lock_link: OnLockLink,
}

/// Names the key and what it must hold; never echoes the stored value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockDeclarationError {
    Missing {
        key: &'static str,
    },
    Invalid {
        key: &'static str,
        expected: &'static str,
    },
}

impl LockDeclarationError {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Missing { key } | Self::Invalid { key, .. } => key,
        }
    }
}

impl std::fmt::Display for LockDeclarationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing { key } => write!(
                f,
                "phone lock declaration `{key}` is missing from {STORE}; the phone stays locked"
            ),
            Self::Invalid { key, expected } => write!(
                f,
                "phone lock declaration `{key}` must be {expected}; the phone stays locked"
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
            .ok_or_else(|| invalid(KEY_ENABLED, "true or false"))?;
        let after_background_secs = field(KEY_AFTER_BACKGROUND_SECS)?
            .as_u64()
            .and_then(|s| u32::try_from(s).ok())
            .ok_or_else(|| invalid(KEY_AFTER_BACKGROUND_SECS, "a whole number of seconds"))?;
        let keychain_policy = match field(KEY_KEYCHAIN_POLICY)?.as_str() {
            Some("user-presence") => KeychainPolicy::UserPresence,
            Some("biometry-current-set") => KeychainPolicy::BiometryCurrentSet,
            _ => {
                return Err(invalid(
                    KEY_KEYCHAIN_POLICY,
                    "\"user-presence\" or \"biometry-current-set\"",
                ))
            }
        };
        let on_lock_link = match field(KEY_ON_LOCK_LINK)?.as_str() {
            Some("close") => OnLockLink::Close,
            Some("keep") => OnLockLink::Keep,
            _ => return Err(invalid(KEY_ON_LOCK_LINK, "\"close\" or \"keep\"")),
        };
        Ok(Self {
            enabled,
            after_background_secs,
            keychain_policy,
            on_lock_link,
        })
    }

    /// The access policy the device key is written under. Disabling the lock is the only route
    /// to a key readable without the user present.
    pub fn device_key_policy(&self) -> crate::link_identity::AccessPolicy {
        use crate::link_identity::AccessPolicy;
        match (self.enabled, self.keychain_policy) {
            (false, _) => AccessPolicy::DeviceUnlocked,
            (true, KeychainPolicy::UserPresence) => AccessPolicy::UserPresence,
            (true, KeychainPolicy::BiometryCurrentSet) => AccessPolicy::BiometryCurrentSet,
        }
    }
}

/// Entries to write so an empty store carries the shipped default. A store holding ANY lock key
/// is the user's declaration and gets nothing, so a partial one fails loud instead of being
/// completed behind the user's back.
pub fn seed(get: impl Fn(&str) -> Option<Value>) -> Vec<(&'static str, Value)> {
    if KEYS.iter().any(|key| get(key).is_some()) {
        return Vec::new();
    }
    let Ok(Value::Object(shipped)) = serde_json::from_str::<Value>(SHIPPED_DEFAULT) else {
        return Vec::new();
    };
    KEYS.iter()
        .filter_map(|key| shipped.get(*key).map(|v| (*key, v.clone())))
        .collect()
}

/// One reading of both clocks. On Apple targets `Instant` is `CLOCK_UPTIME_RAW`, which stops
/// while the device sleeps; the wall clock keeps running but the user can set it. Reading both
/// means neither alone can hold the phone open.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub monotonic: Instant,
    pub wall: SystemTime,
}

impl Moment {
    pub fn now() -> Self {
        Self {
            monotonic: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    /// The larger of the two clocks' answers; a wall clock set backwards has none and reads as
    /// unbounded.
    fn elapsed_since(&self, earlier: &Moment) -> Duration {
        let monotonic = self.monotonic.saturating_duration_since(earlier.monotonic);
        match self.wall.duration_since(earlier.wall) {
            Ok(wall) => monotonic.max(wall),
            Err(_) => Duration::MAX,
        }
    }
}

enum Gate {
    Locked,
    /// `None` only when the user declared the lock off: the key is then read without a prompt.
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
    /// The phone locked again while the prompt was up.
    LockedMeanwhile,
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
            Self::LockedMeanwhile => "locked-meanwhile",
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
            Self::LockedMeanwhile => f.write_str("the phone locked again during unlock"),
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
const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;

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

/// Tauri-managed lock state. Cold start is locked unless the user declared the lock off; an
/// unusable declaration is kept so every refusal can name its key.
pub struct PhoneLock {
    declaration: Result<LockDeclaration, LockDeclarationError>,
    gate: Mutex<Gate>,
    /// Bumped by every lock, so an unlock whose prompt straddled one does not open the phone.
    epoch: Mutex<u64>,
    suspended_at: Mutex<Option<Moment>>,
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
            epoch: Mutex::new(0),
            suspended_at: Mutex::new(None),
        }
    }

    pub fn is_locked(&self) -> bool {
        matches!(*held(&self.gate), Gate::Locked)
    }

    pub fn declaration(&self) -> Result<&LockDeclaration, &LockDeclarationError> {
        self.declaration.as_ref()
    }

    fn lock_declared_off(&self) -> bool {
        matches!(&self.declaration, Ok(d) if !d.enabled)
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

    /// Locks and drops the cached key. Returns what the declaration says the live link does, or
    /// `None` when the lock is declared off and nothing changed.
    pub fn lock(&self) -> Option<OnLockLink> {
        if self.lock_declared_off() {
            return None;
        }
        *held(&self.epoch) += 1;
        *held(&self.gate) = Gate::Locked;
        Some(
            self.declaration
                .as_ref()
                .map_or(OnLockLink::Close, |d| d.on_lock_link),
        )
    }

    /// Stamped on resign-active, which also fires while the unlock prompt is up; locking here
    /// would make the prompt re-lock the phone it is unlocking.
    pub fn on_suspended(&self, at: Moment) {
        *held(&self.suspended_at) = Some(at);
    }

    /// Locks when the app was away at least the declared interval. A resume with no stamp has no
    /// proof it was away briefly, so it locks.
    pub fn on_resumed(&self, at: Moment) -> Option<OnLockLink> {
        let away = held(&self.suspended_at)
            .take()
            .map_or(Duration::MAX, |then| at.elapsed_since(&then));
        let interval = self.declaration.as_ref().map_or(Duration::ZERO, |d| {
            Duration::from_secs(u64::from(d.after_background_secs))
        });
        if away >= interval {
            self.lock()
        } else {
            None
        }
    }

    /// Reads the device key through the Keychain, which is where Face ID, Touch ID or the
    /// passcode is asked for. The read waits on a person, so it runs on a blocking thread.
    pub async fn unlock(&self, store: Arc<dyn SecretStore>) -> Result<(), UnlockError> {
        let declared = self
            .declaration
            .as_ref()
            .map_err(|e| UnlockError::Undeclared(e.clone()))?;
        if !declared.enabled {
            return Ok(());
        }
        let policy = declared.device_key_policy();
        let epoch = *held(&self.epoch);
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
        let current = held(&self.epoch);
        if *current != epoch {
            return Err(UnlockError::LockedMeanwhile);
        }
        *held(&self.gate) = Gate::Unlocked(Some(key));
        drop(current);
        Ok(())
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
#[tauri::command]
pub async fn phone_unlock(
    secrets: State<'_, Secrets>,
    lock: State<'_, PhoneLock>,
) -> Result<LockState, UnlockError> {
    lock.unlock(secrets.0.clone()).await?;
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

    #[test]
    fn a_missing_or_invalid_lock_declaration_locks_and_names_the_key() {
        // Control: the shipped default parses whole, seeds zero seconds and user presence, and
        // a valid enabled declaration still starts locked.
        let base = shipped();
        let lock = lock_from(&base);
        let declared = lock.declaration().expect("shipped default is valid");
        assert_eq!(declared.after_background_secs, 0);
        assert_eq!(declared.keychain_policy, KeychainPolicy::UserPresence);
        assert_eq!(declared.on_lock_link, OnLockLink::Close);
        assert!(lock.is_locked());

        for key in KEYS {
            let mut missing = base.clone();
            missing.remove(key);
            let lock = lock_from(&missing);
            assert!(lock.is_locked(), "missing {key} left the phone unlocked");
            let err = lock.declaration().expect_err("missing key accepted");
            assert_eq!(err, &LockDeclarationError::Missing { key });
            assert!(err.to_string().contains(key), "{err} does not name {key}");
            assert_eq!(lock.device_key_policy().unwrap_err().key(), key);
        }

        let invalid: [(&str, Value); 8] = [
            (KEY_ENABLED, json!("false")),
            (KEY_ENABLED, json!(0)),
            (KEY_AFTER_BACKGROUND_SECS, json!(-1)),
            (KEY_AFTER_BACKGROUND_SECS, json!(1.5)),
            (KEY_AFTER_BACKGROUND_SECS, json!(u64::from(u32::MAX) + 1)),
            (KEY_KEYCHAIN_POLICY, json!("face-only")),
            (KEY_ON_LOCK_LINK, json!(true)),
            (KEY_ON_LOCK_LINK, json!("Close")),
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
            assert!(err.to_string().contains(key));
        }

        // Only a whole declaration saying `false` starts unlocked.
        let mut off = base.clone();
        off.insert(KEY_ENABLED.into(), json!(false));
        assert!(!lock_from(&off).is_locked());

        // An empty store is seeded with the shipped default; a partial one is left to fail loud.
        let empty = HashMap::<String, Value>::new();
        let seeded: HashMap<String, Value> = seed(|k| empty.get(k).cloned())
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        assert_eq!(seeded, base);
        let mut partial = HashMap::new();
        partial.insert(KEY_ENABLED.to_owned(), json!(false));
        assert!(seed(|k| partial.get(k).cloned()).is_empty());
        assert!(lock_from(&partial).is_locked());
    }

    use crate::link_commands::PIN_ACCOUNT;
    use crate::link_identity::{AccessPolicy, MemoryStore, StoreOp, ACCOUNT};
    use tauri::async_runtime::block_on;

    /// A paired phone: a pin, and a device key under user presence.
    fn paired_store() -> (Arc<MemoryStore>, StaticKeypair) {
        let store = Arc::new(MemoryStore::default());
        let kp = StaticKeypair::generate().unwrap();
        store
            .write(PIN_ACCOUNT, b"pin", AccessPolicy::DeviceUnlocked)
            .unwrap();
        store
            .write(ACCOUNT, kp.private(), AccessPolicy::UserPresence)
            .unwrap();
        (store, kp)
    }

    fn after(at: Moment, monotonic: Duration, wall: Duration) -> Moment {
        Moment {
            monotonic: at.monotonic + monotonic,
            wall: at.wall + wall,
        }
    }

    #[test]
    fn resume_at_the_declared_interval_locks_and_one_second_before_does_not() {
        // 37 s is no value the shipped default carries: a pass proves the declaration was read.
        let mut declared = shipped();
        declared.insert(KEY_AFTER_BACKGROUND_SECS.into(), json!(37));
        let lock = lock_from(&declared);
        let (store, kp) = paired_store();
        let unlock = |lock: &PhoneLock| {
            block_on(lock.unlock(store.clone())).expect("unlocks");
            assert!(!lock.is_locked());
        };
        let interval = Duration::from_secs(37);
        let second = Duration::from_secs(1);
        let t0 = Moment::now();

        unlock(&lock);
        lock.on_suspended(t0);
        let early = after(t0, interval - second, interval - second);
        assert_eq!(lock.on_resumed(early), None, "locked one second early");
        assert!(!lock.is_locked());
        let cached = lock
            .unlocked_key()
            .expect("still unlocked")
            .expect("key cached");
        assert_eq!(cached.public(), kp.public());

        lock.on_suspended(t0);
        assert_eq!(
            lock.on_resumed(after(t0, interval, interval)),
            Some(OnLockLink::Close)
        );
        assert!(lock.is_locked());
        assert_eq!(lock.unlocked_key().err(), Some(Refusal::Locked));

        // Guard: the device slept, so the monotonic clock saw one second and the wall clock the
        // whole interval.
        unlock(&lock);
        lock.on_suspended(t0);
        assert!(lock.on_resumed(after(t0, second, interval)).is_some());
        assert!(lock.is_locked());

        // Guard: a wall clock set backwards cannot hold the phone open.
        unlock(&lock);
        lock.on_suspended(t0);
        let backwards = Moment {
            monotonic: t0.monotonic + second,
            wall: t0.wall - Duration::from_secs(3600),
        };
        assert!(lock.on_resumed(backwards).is_some());
        assert!(lock.is_locked());

        // Guard: a resume with no stamp locks.
        unlock(&lock);
        assert!(lock.on_resumed(t0).is_some());
        assert!(lock.is_locked());

        // Guard: a lock declared off never locks, however long the app was away.
        let mut off = declared.clone();
        off.insert(KEY_ENABLED.into(), json!(false));
        let off = lock_from(&off);
        off.on_suspended(t0);
        let day = Duration::from_secs(86_400);
        assert_eq!(off.on_resumed(after(t0, day, day)), None);
        assert!(!off.is_locked());
    }

    /// Fails every device-key read with one OSStatus, as a prompting Keychain read does.
    struct Faulting {
        inner: MemoryStore,
        status: i32,
    }

    impl SecretStore for Faulting {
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

        // Guard: an undeclared lock refuses naming the key.
        let mut missing = shipped();
        missing.remove(KEY_KEYCHAIN_POLICY);
        let undeclared = lock_from(&missing);
        let (store, _) = paired_store();
        let err = block_on(undeclared.unlock(store)).expect_err("undeclared refused");
        assert!(err.to_string().contains(KEY_KEYCHAIN_POLICY), "{err}");
        assert!(undeclared.is_locked());

        // Control: the success path unlocks with the stored key.
        let (store, kp) = paired_store();
        block_on(lock.unlock(store)).expect("unlocks");
        assert!(!lock.is_locked());
        let cached = lock.unlocked_key().unwrap().unwrap();
        assert_eq!(cached.public(), kp.public());
    }
}
