//! The phone's long-term link identity: one X25519 static key, private half held ONLY in the
//! iOS Keychain. The webview sees the public key as hex and nothing else; nothing is written to
//! the app container.

use hylla_remote_link::handshake::{StaticKeypair, KEY_LEN};

pub const SERVICE: &str = "io.hylla.mobile.link";
pub const ACCOUNT: &str = "device-static";

/// Typed so a corrupt entry is surfaced, never regenerated over. Messages carry no key bytes.
#[derive(Debug)]
pub enum IdentityError {
    /// The stored entry is not a 32-byte private key. Replacing it silently would orphan every
    /// desktop that enrolled the old key; the user must `link_forget` deliberately.
    Corrupt {
        len: usize,
    },
    Keychain {
        status: i32,
    },
    Crypto(hylla_remote_link::handshake::LinkError),
    Unsupported,
    /// A data-only Keychain search answered with something other than one data blob.
    UnexpectedKeychainResult,
    /// No usable lock declaration, so no policy to write the key under.
    LockDeclaration(crate::phone_lock::LockDeclarationError),
    /// Moving the key under its declared policy failed after the unprotected entry was deleted,
    /// and putting it back failed too: the key is gone from the Keychain.
    ProtectAndRestoreFailed {
        protect: Box<IdentityError>,
        restore: Box<IdentityError>,
    },
}

impl std::fmt::Display for IdentityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Corrupt { len } => write!(
                f,
                "stored device key is {len} bytes, expected {KEY_LEN}; forget the link to reset"
            ),
            Self::Keychain { status } => write!(f, "keychain error, OSStatus {status}"),
            Self::Crypto(e) => write!(f, "device key: {e}"),
            Self::Unsupported => write!(f, "device keychain unavailable on this platform"),
            Self::UnexpectedKeychainResult => {
                write!(f, "keychain returned something other than the stored key")
            }
            Self::LockDeclaration(e) => write!(f, "{e}"),
            Self::ProtectAndRestoreFailed { protect, restore } => write!(
                f,
                "device key could not be protected ({protect}) nor restored ({restore}); \
                 forget the link and pair again"
            ),
        }
    }
}

impl std::error::Error for IdentityError {}

impl serde::Serialize for IdentityError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

/// Stored bytes → keypair. Public half is re-derived so storage cannot hold a mismatched pair.
pub fn decode(stored: &[u8]) -> Result<StaticKeypair, IdentityError> {
    let private: [u8; KEY_LEN] = stored
        .try_into()
        .map_err(|_| IdentityError::Corrupt { len: stored.len() })?;
    StaticKeypair::from_private(private).map_err(IdentityError::Crypto)
}

pub fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[usize::from(b >> 4)] as char);
        s.push(DIGITS[usize::from(b & 0x0f)] as char);
    }
    s
}

/// What the Keychain demands before an entry can be read back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessPolicy {
    /// Readable whenever the device is unlocked; no prompt. The pin, and a device key whose lock
    /// the user declared off.
    DeviceUnlocked,
    /// Face ID, Touch ID or passcode on every read; refused on a device with no passcode.
    UserPresence,
    /// The biometrics enrolled at write time on every read; refused with no passcode.
    BiometryCurrentSet,
}

impl AccessPolicy {
    pub fn requires_user(self) -> bool {
        !matches!(self, Self::DeviceUnlocked)
    }
}

/// Serializes load-or-create so two concurrent first calls cannot both generate; the later
/// write would otherwise overwrite the earlier key via the Keychain's update-on-duplicate.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Where the link's secrets live, one entry per account under [`SERVICE`]. The seam exists so
/// host tests run the link commands against memory; the real store is the iOS Keychain.
pub trait SecretStore: Send + Sync {
    /// Prompts the user when the entry's policy demands it.
    fn read(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError>;
    /// Never prompts: an entry that would demand the user reads as absent.
    fn read_unprotected(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError>;
    /// A new entry takes `policy`. An existing entry keeps its own, because the Keychain matches
    /// on access control and updates data only.
    fn write(&self, account: &str, bytes: &[u8], policy: AccessPolicy)
        -> Result<(), IdentityError>;
    /// Deleting an absent entry succeeds.
    fn delete(&self, account: &str) -> Result<(), IdentityError>;
}

/// Tauri-managed handle on the store every link command uses.
#[derive(Clone)]
pub struct Secrets(pub std::sync::Arc<dyn SecretStore>);

/// The iOS Keychain; every other platform refuses with [`IdentityError::Unsupported`].
pub struct Keychain;

impl SecretStore for Keychain {
    fn read(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        keychain::read(account)
    }
    fn read_unprotected(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        keychain::read_unprotected(account)
    }
    fn write(
        &self,
        account: &str,
        bytes: &[u8],
        policy: AccessPolicy,
    ) -> Result<(), IdentityError> {
        keychain::write(account, bytes, policy)
    }
    fn delete(&self, account: &str) -> Result<(), IdentityError> {
        keychain::delete(account)
    }
}

#[cfg(target_os = "ios")]
mod keychain {
    use super::{AccessPolicy, IdentityError, SERVICE};
    use security_framework::access_control::{ProtectionMode, SecAccessControl};
    use security_framework::item::{ItemClass, ItemSearchOptions, SearchResult};
    use security_framework::passwords::{
        delete_generic_password_options, generic_password, set_generic_password_options,
        AccessControlOptions, PasswordOptions,
    };
    /// Security.framework's `errSecItemNotFound`; restated because security-framework-sys is
    /// not a direct dependency of this shell.
    #[allow(non_upper_case_globals)]
    const errSecItemNotFound: i32 = -25300;

    fn options(account: &str) -> PasswordOptions {
        let mut o = PasswordOptions::new_generic_password(SERVICE, account);
        // Some(false): only the device-local store, so no entry ever rides iCloud Keychain.
        o.set_access_synchronized(Some(false));
        o
    }

    fn status(e: security_framework::base::Error) -> IdentityError {
        IdentityError::Keychain { status: e.code() }
    }

    pub fn read(account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        match generic_password(options(account)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.code() == errSecItemNotFound => Ok(None),
            Err(e) => Err(status(e)),
        }
    }

    /// `kSecUseAuthenticationUISkip` (via `skip_authenticated_items`) silently skips every item
    /// that would need UI, so a protected entry reads as absent instead of prompting.
    pub fn read_unprotected(account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        let found = ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(SERVICE)
            .account(account)
            .load_data(true)
            .skip_authenticated_items(true)
            .search();
        match found {
            Ok(results) => match results.as_slice() {
                [] => Ok(None),
                [SearchResult::Data(bytes)] => Ok(Some(bytes.clone())),
                _ => Err(IdentityError::UnexpectedKeychainResult),
            },
            Err(e) if e.code() == errSecItemNotFound => Ok(None),
            Err(e) => Err(status(e)),
        }
    }

    pub fn write(account: &str, bytes: &[u8], policy: AccessPolicy) -> Result<(), IdentityError> {
        let mut o = options(account);
        // ThisDeviceOnly: excluded from backups and device migration. PasscodeSet: a protected
        // entry cannot be stored without a device passcode, and vanishes if it is removed.
        let (protection, flags) = match policy {
            AccessPolicy::DeviceUnlocked => {
                (ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly, 0)
            }
            AccessPolicy::UserPresence => (
                ProtectionMode::AccessibleWhenPasscodeSetThisDeviceOnly,
                AccessControlOptions::USER_PRESENCE.bits(),
            ),
            AccessPolicy::BiometryCurrentSet => (
                ProtectionMode::AccessibleWhenPasscodeSetThisDeviceOnly,
                AccessControlOptions::BIOMETRY_CURRENT_SET.bits(),
            ),
        };
        let access =
            SecAccessControl::create_with_protection(Some(protection), flags).map_err(status)?;
        o.set_access_control(access);
        set_generic_password_options(bytes, o).map_err(status)
    }

    pub fn delete(account: &str) -> Result<(), IdentityError> {
        match delete_generic_password_options(options(account)) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == errSecItemNotFound => Ok(()),
            Err(e) => Err(status(e)),
        }
    }
}

#[cfg(not(target_os = "ios"))]
mod keychain {
    use super::{AccessPolicy, IdentityError};
    pub fn read(_: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        Err(IdentityError::Unsupported)
    }
    pub fn read_unprotected(_: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        Err(IdentityError::Unsupported)
    }
    pub fn write(_: &str, _: &[u8], _: AccessPolicy) -> Result<(), IdentityError> {
        Err(IdentityError::Unsupported)
    }
    pub fn delete(_: &str) -> Result<(), IdentityError> {
        Err(IdentityError::Unsupported)
    }
}

/// Loads the device key, generating and storing it under `policy` on first use only.
pub fn load_or_create(
    store: &dyn SecretStore,
    policy: AccessPolicy,
) -> Result<StaticKeypair, IdentityError> {
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(kp) = load_locked(store, policy)? {
        return Ok(kp);
    }
    let kp = StaticKeypair::generate().map_err(IdentityError::Crypto)?;
    store.write(ACCOUNT, kp.private(), policy)?;
    Ok(kp)
}

/// Loads the device key and never creates one: a missing key is the caller's to report, since
/// a regenerated key would orphan every desktop that enrolled the old one.
pub fn load(
    store: &dyn SecretStore,
    policy: AccessPolicy,
) -> Result<Option<StaticKeypair>, IdentityError> {
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    load_locked(store, policy)
}

fn load_locked(
    store: &dyn SecretStore,
    policy: AccessPolicy,
) -> Result<Option<StaticKeypair>, IdentityError> {
    if policy.requires_user() {
        if let Some(stored) = store.read_unprotected(ACCOUNT)? {
            return protect(store, &stored, policy).map(Some);
        }
    }
    store
        .read(ACCOUNT)?
        .map(|stored| decode(&stored))
        .transpose()
}

/// Read, delete, add: a re-write would keep the old access control (see [`SecretStore::write`]).
/// The same bytes go back, since a new key would orphan every desktop that enrolled this one.
fn protect(
    store: &dyn SecretStore,
    stored: &[u8],
    policy: AccessPolicy,
) -> Result<StaticKeypair, IdentityError> {
    let kp = decode(stored)?;
    store.delete(ACCOUNT)?;
    if let Err(protect) = store.write(ACCOUNT, stored, policy) {
        return Err(
            match store.write(ACCOUNT, stored, AccessPolicy::DeviceUnlocked) {
                Ok(()) => protect,
                Err(restore) => IdentityError::ProtectAndRestoreFailed {
                    protect: Box::new(protect),
                    restore: Box::new(restore),
                },
            },
        );
    }
    Ok(kp)
}

pub fn forget(store: &dyn SecretStore) -> Result<(), IdentityError> {
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    store.delete(ACCOUNT)
}

/// Public key only; the private half never crosses into the webview.
#[tauri::command]
pub fn link_device_public_key(
    secrets: tauri::State<'_, Secrets>,
    lock: tauri::State<'_, crate::phone_lock::PhoneLock>,
) -> Result<String, IdentityError> {
    let policy = lock
        .device_key_policy()
        .map_err(IdentityError::LockDeclaration)?;
    load_or_create(secrets.0.as_ref(), policy).map(|kp| to_hex(kp.public()))
}

/// One call a [`MemoryStore`] saw, in order; the account is recorded, never bytes.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StoreOp {
    Read(String),
    ReadUnprotected(String),
    Write(String, AccessPolicy),
    Delete(String),
}

/// Host-test stand-in for the Keychain: keeps each entry's policy, and a protected entry reads as
/// absent to `read_unprotected` exactly as the Keychain's skip-UI search does.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryStore {
    entries: std::sync::Mutex<std::collections::HashMap<String, (Vec<u8>, AccessPolicy)>>,
    ops: std::sync::Mutex<Vec<StoreOp>>,
    /// Writes under this policy fail, as a protected write does on a device with no passcode.
    refuse: Option<AccessPolicy>,
}

#[cfg(test)]
impl MemoryStore {
    pub(crate) fn refusing(policy: AccessPolicy) -> Self {
        Self {
            refuse: Some(policy),
            ..Self::default()
        }
    }
    pub(crate) fn get(&self, account: &str) -> Option<Vec<u8>> {
        self.entries
            .lock()
            .unwrap()
            .get(account)
            .map(|(b, _)| b.clone())
    }
    pub(crate) fn policy(&self, account: &str) -> Option<AccessPolicy> {
        self.entries.lock().unwrap().get(account).map(|(_, p)| *p)
    }
    pub(crate) fn ops(&self) -> Vec<StoreOp> {
        self.ops.lock().unwrap().clone()
    }
    fn log(&self, op: StoreOp) {
        self.ops.lock().unwrap().push(op);
    }
}

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn read(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        self.log(StoreOp::Read(account.to_owned()));
        Ok(self.get(account))
    }
    fn read_unprotected(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        self.log(StoreOp::ReadUnprotected(account.to_owned()));
        Ok(self
            .entries
            .lock()
            .unwrap()
            .get(account)
            .filter(|(_, p)| !p.requires_user())
            .map(|(b, _)| b.clone()))
    }
    fn write(
        &self,
        account: &str,
        bytes: &[u8],
        policy: AccessPolicy,
    ) -> Result<(), IdentityError> {
        self.log(StoreOp::Write(account.to_owned(), policy));
        if self.refuse == Some(policy) {
            return Err(IdentityError::Keychain { status: -25293 });
        }
        let mut entries = self.entries.lock().unwrap();
        // The Keychain updates data only; an existing entry keeps the policy it was added with.
        let kept = entries.get(account).map_or(policy, |(_, p)| *p);
        entries.insert(account.to_owned(), (bytes.to_vec(), kept));
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), IdentityError> {
        self.log(StoreOp::Delete(account.to_owned()));
        self.entries.lock().unwrap().remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_key_decodes_to_its_public_half_and_a_wrong_length_entry_is_corrupt() {
        let kp = StaticKeypair::generate().unwrap();
        assert_eq!(decode(kp.private()).unwrap().public(), kp.public());
        assert!(matches!(
            decode(&kp.private()[..31]),
            Err(IdentityError::Corrupt { len: 31 })
        ));
        assert!(matches!(
            decode(&[]),
            Err(IdentityError::Corrupt { len: 0 })
        ));
        assert_eq!(to_hex(&[0x00, 0xab, 0x0f]), "00ab0f");
    }

    #[test]
    fn a_device_key_write_carries_the_declared_access_policy() {
        for policy in [
            AccessPolicy::UserPresence,
            AccessPolicy::BiometryCurrentSet,
            AccessPolicy::DeviceUnlocked,
        ] {
            let store = MemoryStore::default();
            let kp = load_or_create(&store, policy).expect("first load creates");
            assert_eq!(store.policy(ACCOUNT), Some(policy), "{policy:?}");
            assert!(store
                .ops()
                .contains(&StoreOp::Write(ACCOUNT.into(), policy)));
            assert_eq!(store.get(ACCOUNT).as_deref(), Some(&kp.private()[..]));
            // A second load reads the same key back and writes nothing.
            let writes = store.ops().len();
            let again = load_or_create(&store, policy).expect("second load reads");
            assert_eq!(again.public(), kp.public());
            assert!(!store.ops()[writes..]
                .iter()
                .any(|op| matches!(op, StoreOp::Write(..) | StoreOp::Delete(_))));
        }
    }

    #[test]
    fn an_unprotected_device_key_is_rewritten_under_the_policy_with_identical_bytes() {
        let old = StaticKeypair::generate().unwrap();
        let store = MemoryStore::default();
        store
            .write(ACCOUNT, old.private(), AccessPolicy::DeviceUnlocked)
            .unwrap();
        let before = store.ops().len();

        let kp = load_or_create(&store, AccessPolicy::UserPresence).expect("migrates");

        assert_eq!(kp.public(), old.public(), "migration changed the key");
        assert_eq!(store.get(ACCOUNT).as_deref(), Some(&old.private()[..]));
        assert_eq!(store.policy(ACCOUNT), Some(AccessPolicy::UserPresence));
        assert_eq!(
            store.ops()[before..],
            [
                StoreOp::ReadUnprotected(ACCOUNT.into()),
                StoreOp::Delete(ACCOUNT.into()),
                StoreOp::Write(ACCOUNT.into(), AccessPolicy::UserPresence),
            ],
            "migration is read, delete, add; a plain re-write keeps the old policy"
        );
        // Already protected: nothing moves again.
        let settled = store.ops().len();
        load_or_create(&store, AccessPolicy::UserPresence).unwrap();
        assert!(!store.ops()[settled..]
            .iter()
            .any(|op| matches!(op, StoreOp::Write(..) | StoreOp::Delete(_))));

        // Guard: a protected write the device refuses puts the same bytes back unprotected and
        // reports the refusal, never leaving the Keychain without the key.
        let refusing = MemoryStore::refusing(AccessPolicy::UserPresence);
        refusing
            .write(ACCOUNT, old.private(), AccessPolicy::DeviceUnlocked)
            .unwrap();
        let err = load_or_create(&refusing, AccessPolicy::UserPresence)
            .expect_err("refused protection reported");
        assert!(matches!(err, IdentityError::Keychain { .. }), "{err}");
        assert_eq!(refusing.get(ACCOUNT).as_deref(), Some(&old.private()[..]));
        assert_eq!(refusing.policy(ACCOUNT), Some(AccessPolicy::DeviceUnlocked));

        // Guard: a corrupt unprotected entry is surfaced and left in place, never moved.
        let corrupt = MemoryStore::default();
        corrupt
            .write(ACCOUNT, &[7; 5], AccessPolicy::DeviceUnlocked)
            .unwrap();
        assert!(matches!(
            load_or_create(&corrupt, AccessPolicy::UserPresence),
            Err(IdentityError::Corrupt { len: 5 })
        ));
        assert!(!corrupt
            .ops()
            .iter()
            .any(|op| matches!(op, StoreOp::Delete(_))));
    }
}
