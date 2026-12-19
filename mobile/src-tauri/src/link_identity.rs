//! The phone's long-term link identity: one X25519 static key, private half held ONLY in the
//! iOS Keychain. The webview sees the public key as hex and nothing else; nothing is written to
//! the app container.

use hylla_remote_link::handshake::{StaticKeypair, KEY_LEN};

pub const SERVICE: &str = "io.hylla.mobile.link";
/// Where a new device key is saved, and where every older build kept it.
pub const ACCOUNT: &str = "device-static";
/// The device key's other slot. A move adds the key to the slot not holding it and only then
/// deletes the old one, so the key moves between the two and is never rewritten in place.
pub const ALT_ACCOUNT: &str = "device-static-alt";
/// The key lives in exactly one of these, and in both only while a move is under way.
pub const SLOTS: [&str; 2] = [ACCOUNT, ALT_ACCOUNT];
/// Which policy the device key was last written under. The Keychain cannot answer that, and
/// without the record a key written under another policy, or by an older build, would keep that
/// protection for good. It holds no secret, so it is written unprotected.
pub const PROTECTION_ACCOUNT: &str = "device-static-protection";

/// Typed so a corrupt entry is surfaced, never regenerated over. Messages carry no key bytes.
#[derive(Debug)]
pub enum IdentityError {
    UnlockRequired,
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
    /// The copy a move wrote read back as other bytes, so it was removed and the key left where
    /// it was.
    ReadBack,
    /// Both slots hold a device key and they differ, which no move produces; throwing either
    /// away on a guess could orphan every desktop that enrolled it.
    TwoKeys,
}

impl std::fmt::Display for IdentityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnlockRequired => f.write_str("Unlock to finish saving the pairing."),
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
            Self::ReadBack => write!(
                f,
                "device key did not read back as saved, so it stays under its old unlock method"
            ),
            Self::TwoKeys => write!(
                f,
                "two different device keys are stored; forget the link and pair again"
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
    let mut private: [u8; KEY_LEN] = stored
        .try_into()
        .map_err(|_| IdentityError::Corrupt { len: stored.len() })?;
    let key = StaticKeypair::from_private(private).map_err(IdentityError::Crypto);
    wipe(&mut private);
    key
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
    /// Face ID or Touch ID on every read, falling back to the passcode; refused on a device with
    /// no passcode.
    UserPresence,
    /// The device passcode on every read, never biometry; refused on a device with no passcode.
    DevicePasscode,
}

impl AccessPolicy {
    pub const ALL: [Self; 3] = [
        Self::DeviceUnlocked,
        Self::UserPresence,
        Self::DevicePasscode,
    ];

    pub fn requires_user(self) -> bool {
        !matches!(self, Self::DeviceUnlocked)
    }

    /// How [`PROTECTION_ACCOUNT`] spells this policy.
    pub fn record(self) -> &'static [u8] {
        match self {
            Self::DeviceUnlocked => b"device-unlocked",
            Self::UserPresence => b"user-presence",
            Self::DevicePasscode => b"device-passcode",
        }
    }
}

/// What the Keychain write is handed. Only [`access::KeychainAccess::for_policy`] makes one, so the
/// iOS write forwards a value it cannot choose, and host tests pin every value it can be handed.
pub mod access {
    use super::AccessPolicy;

    /// The `kSecAttrAccessible` class an entry is written under. Both are ThisDeviceOnly: excluded
    /// from backups and device migration.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Accessible {
        WhenUnlockedThisDeviceOnly,
        /// Cannot be stored without a device passcode, and vanishes if the passcode is removed.
        WhenPasscodeSetThisDeviceOnly,
    }

    /// `SecAccessControlCreateFlags` bits from Security.framework's `SecAccessControl.h`. The iOS
    /// build asserts they match security-framework's `AccessControlOptions`.
    const USER_PRESENCE: usize = 1 << 0;
    const DEVICE_PASSCODE: usize = 1 << 4;

    /// Fields are private to this module, so nothing else can build one with other values.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct KeychainAccess {
        accessible: Accessible,
        flags: usize,
    }

    impl KeychainAccess {
        pub const fn for_policy(policy: AccessPolicy) -> Self {
            match policy {
                AccessPolicy::DeviceUnlocked => Self {
                    accessible: Accessible::WhenUnlockedThisDeviceOnly,
                    flags: 0,
                },
                AccessPolicy::UserPresence => Self {
                    accessible: Accessible::WhenPasscodeSetThisDeviceOnly,
                    flags: USER_PRESENCE,
                },
                AccessPolicy::DevicePasscode => Self {
                    accessible: Accessible::WhenPasscodeSetThisDeviceOnly,
                    flags: DEVICE_PASSCODE,
                },
            }
        }

        pub const fn accessible(self) -> Accessible {
            self.accessible
        }

        /// The access-control constraint; `0` is none.
        pub const fn flags(self) -> usize {
            self.flags
        }
    }
}

/// Serializes load-or-create so two concurrent first calls cannot both generate; the later
/// write would otherwise overwrite the earlier key via the Keychain's update-on-duplicate.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(any(test, target_os = "ios"))]
fn presence(status: i32) -> Result<bool, IdentityError> {
    match status {
        // Only for a no-data check after a successful add, never a data read.
        0 | crate::phone_lock::ERR_SEC_INTERACTION_NOT_ALLOWED => Ok(true),
        -25300 => Ok(false), // errSecItemNotFound
        status => Err(IdentityError::Keychain { status }),
    }
}

/// Where the link's secrets live, one entry per account under [`SERVICE`]. The seam exists so
/// host tests run the link commands against memory; the real store is the iOS Keychain.
pub trait SecretStore: Send + Sync {
    /// Presence only, no data or authentication UI.
    fn exists(&self, account: &str) -> Result<bool, IdentityError>;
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

pub(crate) mod promotion;

/// The only route from a command to the Keychain. Hold the guard through
/// cache changes too: a concurrent unlock must not restore a retired key.
pub struct Secrets(tauri::async_runtime::Mutex<Ready>);

enum State {
    Recover,
    Live,
    Pending(u64),
    Cleanup(Vec<u8>),
}

pub(crate) struct Ready {
    store: std::sync::Arc<dyn SecretStore>,
    state: State,
    generation: u64,
}

impl Secrets {
    pub fn new(store: std::sync::Arc<dyn SecretStore>) -> Self {
        Self(tauri::async_runtime::Mutex::new(Ready {
            store,
            state: State::Recover,
            generation: 0,
        }))
    }

    pub(crate) async fn ready(
        &self,
    ) -> Result<impl std::ops::DerefMut<Target = Ready> + '_, IdentityError> {
        let mut ready = self.0.lock().await;
        if matches!(ready.state, State::Recover) {
            let (old, _) = promotion::reconcile(ready.store.as_ref(), None)?;
            ready.state = old.map_or(State::Live, State::Cleanup);
        }
        Ok(ready)
    }

    /// Only explicit unlock may read a protected pending key. Return that
    /// authenticated key for the gate rather than asking for it twice.
    pub(crate) async fn unlocking(
        &self,
        policy: AccessPolicy,
    ) -> Result<
        (
            impl std::ops::DerefMut<Target = Ready> + '_,
            Option<StaticKeypair>,
        ),
        IdentityError,
    > {
        let mut ready = self.0.lock().await;
        let mut key = None;
        if matches!(ready.state, State::Recover) {
            let store = ready.store();
            let (old, recovered) = tauri::async_runtime::spawn_blocking(move || {
                promotion::reconcile(store.as_ref(), Some(policy))
            })
            .await
            .map_err(|_| IdentityError::UnexpectedKeychainResult)??;
            ready.state = old.map_or(State::Live, State::Cleanup);
            key = recovered;
        }
        Ok((ready, key))
    }

    /// Explicit Forget is the sole escape from an unreadable journal. It
    /// never reads a key or asks replay to succeed before deleting it.
    pub(crate) async fn erase(
        &self,
        lock: &crate::phone_lock::PhoneLock,
        session: &crate::link_commands::LinkSession,
    ) -> Result<(), IdentityError> {
        let mut ready = self.0.lock().await;
        session.stop_forget().await;
        lock.recache(None);
        ready.state = State::Recover;
        let store = ready.store.as_ref();
        promotion::erase(store)?;
        ready.state = State::Live;
        Ok(())
    }
}

impl Ready {
    pub async fn device(&self, policy: AccessPolicy) -> Result<StaticKeypair, IdentityError> {
        let store = self.store();
        tauri::async_runtime::spawn_blocking(move || load_or_create(store.as_ref(), policy))
            .await
            .map_err(|_| IdentityError::UnexpectedKeychainResult)?
    }
    pub fn store(&self) -> std::sync::Arc<dyn SecretStore> {
        self.store.clone()
    }
    pub fn previous(&self) -> Option<&[u8]> {
        match &self.state {
            State::Cleanup(old) => Some(old),
            _ => None,
        }
    }
    pub fn begin(
        &mut self,
        policy: AccessPolicy,
        old: Vec<u8>,
    ) -> Result<(u64, promotion::Replacement), IdentityError> {
        if matches!(self.state, State::Pending(_)) {
            promotion::discard(self.store.as_ref())?;
        }
        self.state = State::Recover;
        let attempt = promotion::Replacement::begin(self.store.as_ref(), policy, old)?;
        self.generation += 1;
        self.state = State::Pending(self.generation);
        Ok((self.generation, attempt))
    }
    pub fn owns(&self, id: u64) -> bool {
        matches!(self.state, State::Pending(n) if n == id)
    }
    pub fn abandon(&mut self, id: u64) -> Result<(), IdentityError> {
        if self.owns(id) {
            self.state = State::Recover;
            promotion::discard(self.store.as_ref())?;
            self.state = State::Live;
        }
        Ok(())
    }
    pub fn promote(
        &mut self,
        attempt: &promotion::Replacement,
        pin: &[u8],
    ) -> Result<(), IdentityError> {
        self.state = State::Recover;
        attempt.promote(self.store.as_ref(), pin)?;
        self.state = State::Cleanup(attempt.previous().to_vec());
        Ok(())
    }
    pub fn cleaned(&mut self) -> Result<(), IdentityError> {
        if self.previous().is_some() {
            promotion::cleaned(self.store.as_ref())?;
            self.state = State::Live;
        }
        Ok(())
    }
}

/// The iOS Keychain; every other platform refuses with [`IdentityError::Unsupported`].
pub struct Keychain;

impl SecretStore for Keychain {
    fn exists(&self, account: &str) -> Result<bool, IdentityError> {
        keychain::exists(account)
    }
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
        keychain::write(account, bytes, access::KeychainAccess::for_policy(policy))
    }
    fn delete(&self, account: &str) -> Result<(), IdentityError> {
        keychain::delete(account)
    }
}

#[cfg(target_os = "ios")]
#[path = "keychain_ios.rs"]
mod keychain;

/// Refuses every call. Under test it also keeps what the write was handed, so a host test sees
/// the access [`Keychain`] passes on for each policy.
#[cfg(not(target_os = "ios"))]
mod keychain {
    use super::access::KeychainAccess;
    use super::IdentityError;

    #[cfg(test)]
    thread_local! {
        pub static HANDED: std::cell::RefCell<Vec<KeychainAccess>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    pub fn exists(_: &str) -> Result<bool, IdentityError> {
        Err(IdentityError::Unsupported)
    }
    pub fn read(_: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        Err(IdentityError::Unsupported)
    }
    pub fn read_unprotected(_: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        Err(IdentityError::Unsupported)
    }
    #[cfg_attr(not(test), allow(unused_variables))]
    pub fn write(_: &str, _: &[u8], access: KeychainAccess) -> Result<(), IdentityError> {
        #[cfg(test)]
        HANDED.with(|h| h.borrow_mut().push(access));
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
    // A record an earlier key left would describe this one if the record below failed to land.
    store.delete(PROTECTION_ACCOUNT)?;
    store.write(ACCOUNT, kp.private(), policy)?;
    record_or_report(store, policy);
    Ok(kp)
}

/// A failure the caller is not failed for still reaches the log, in words the owner can act on.
fn report(message: String) {
    eprintln!("{message}");
    #[cfg(test)]
    REPORTED.with(|r| r.borrow_mut().push(message));
}

#[cfg(test)]
thread_local! {
    static REPORTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn record_protection(store: &dyn SecretStore, policy: AccessPolicy) -> Result<(), IdentityError> {
    store.write(
        PROTECTION_ACCOUNT,
        policy.record(),
        AccessPolicy::DeviceUnlocked,
    )
}

/// Called once the key is already where it belongs and the record already cleared, so a record
/// that fails to land leaves none, never a wrong one, and never fails the caller: failing would
/// lock the owner out of a key that is fine. The next prompted unlock finds no record, saves the
/// key again and writes the record again.
fn record_or_report(store: &dyn SecretStore, policy: AccessPolicy) {
    if let Err(e) = record_protection(store, policy) {
        report(format!(
            "device key: saved, but the note of how it is protected was not ({e}); \
             the next unlock saves it again"
        ));
    }
}

/// The policy the device key was last written under; `None` when no record says, or it says
/// something this build does not know.
fn recorded_protection(store: &dyn SecretStore) -> Result<Option<AccessPolicy>, IdentityError> {
    Ok(store
        .read_unprotected(PROTECTION_ACCOUNT)?
        .and_then(|stored| {
            AccessPolicy::ALL
                .into_iter()
                .find(|policy| policy.record() == stored.as_slice())
        }))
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
    let Some((slot, stored)) = held_key(store)? else {
        return Ok(None);
    };
    let kp = decode(&stored.0)?;
    // Only a lock that is on re-saves: that read was the prompt, so the owner was just present.
    // A lock declared off never lowers a key's protection on its own.
    if !policy.requires_user() {
        return Ok(Some(kp));
    }
    let unprotected = unprotected(store, slot)?;
    // An unreadable record is an unknown one: failing here would lock the owner out of a key
    // that reads fine.
    let recorded = recorded_protection(store).unwrap_or_else(|e| {
        report(format!(
            "device key: the note of how it is protected could not be read ({e}); \
             saving it again under the chosen method"
        ));
        None
    });
    // A key that read back without the prompt is unprotected whatever the record says.
    if !unprotected && recorded == Some(policy) {
        return Ok(Some(kp));
    }
    // Written under another method, or by a build that kept no record: the owner's current
    // choice wins.
    move_key(store, slot, &stored.0, policy)?;
    Ok(Some(kp))
}

fn other_slot(slot: &str) -> &'static str {
    if slot == ACCOUNT {
        ALT_ACCOUNT
    } else {
        ACCOUNT
    }
}

/// Wipe owned Keychain buffers even on decode errors and early returns.
#[derive(PartialEq)]
struct PrivateBytes(Vec<u8>);
impl Drop for PrivateBytes {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}
fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: exclusive reference to one initialized byte. Volatile
        // stores keep the wipe from being removed before deallocation.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}
fn unprotected(store: &dyn SecretStore, slot: &str) -> Result<bool, IdentityError> {
    Ok(store.read_unprotected(slot)?.map(PrivateBytes).is_some())
}

/// The slot holding the device key, and its bytes. Two copies are a move that stopped part way:
/// one is under the method the key had and the other under the one chosen for the move, so
/// either may go, except that an unprotected copy goes before a protected one and finishing never
/// lowers the key. A copy that will not delete stays, and [`move_key`] then leaves the key put.
fn held_key(
    store: &dyn SecretStore,
) -> Result<Option<(&'static str, PrivateBytes)>, IdentityError> {
    let mut held = Vec::with_capacity(SLOTS.len());
    for slot in SLOTS {
        if let Some(bytes) = store.read(slot)? {
            held.push((slot, PrivateBytes(bytes)));
        }
    }
    let Some((second, copy)) = held.pop() else {
        return Ok(None);
    };
    let Some((first, bytes)) = held.pop() else {
        return Ok(Some((second, copy)));
    };
    if bytes != copy {
        return Err(IdentityError::TwoKeys);
    }
    let (keep, drop) = if unprotected(store, first)? && !unprotected(store, second)? {
        (second, first)
    } else {
        (first, second)
    };
    if let Err(e) = store.delete(drop) {
        report(format!(
            "device key: a second copy left by an interrupted save could not be removed ({e}); \
             the next unlock tries again"
        ));
    }
    Ok(Some((keep, bytes)))
}

/// Moves the key out of `from` into the other slot under `policy`, the same bytes, since a new
/// key would orphan every desktop that enrolled this one.
///
/// WHY this order: the Keychain keeps an entry's access control on a re-write (see
/// [`SecretStore::write`]), so a move is a new entry. Renaming that entry back into `from`
/// would be a `SecItemUpdate` on a protected entry, whose prompting no host test can see, so the
/// key instead stays in whichever slot it lands in and [`held_key`] reads both. The record is
/// cleared first and written last, so it is never wrong, only absent; the new copy exists and
/// reads back before the old one goes, so the key's only copy is always under the method it had
/// or the one chosen. A crash between any two calls leaves one of those states, which
/// [`held_key`] settles on the next unlock. A refused or unchecked copy leaves the key where it
/// was, never under a third method.
fn move_key(
    store: &dyn SecretStore,
    from: &'static str,
    stored: &[u8],
    policy: AccessPolicy,
) -> Result<(), IdentityError> {
    let to = other_slot(from);
    // Bookkeeping that cannot be done leaves the key where it is and the unlock open; the next
    // prompted unlock tries again.
    let unmoved = |what: &str, e: IdentityError| {
        report(format!(
            "device key: not moved to the chosen unlock method, since {what} ({e}); \
             the next unlock tries again"
        ));
        Ok(())
    };
    if let Err(e) = store.delete(PROTECTION_ACCOUNT) {
        return unmoved("the note of how it is protected could not be cleared", e);
    }
    if let Err(e) = store.delete(to) {
        return unmoved("a copy left by an interrupted save could not be removed", e);
    }
    store.write(to, stored, policy)?;
    let checked = match store.read(to).map(|bytes| bytes.map(PrivateBytes)) {
        Ok(Some(back)) if back.0 == stored => Ok(()),
        Ok(_) => Err(IdentityError::ReadBack),
        Err(e) => Err(e),
    };
    if let Err(e) = checked {
        if let Err(left) = store.delete(to) {
            report(format!(
                "device key: an unchecked copy could not be removed ({left}); \
                 the next unlock removes it"
            ));
        }
        return Err(e);
    }
    if let Err(e) = store.delete(from) {
        report(format!(
            "device key: saved under the chosen unlock method, but the old copy could not be \
             removed ({e}); the next unlock removes it"
        ));
        return Ok(());
    }
    record_or_report(store, policy);
    Ok(())
}

pub fn forget(store: &dyn SecretStore) -> Result<(), IdentityError> {
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for slot in SLOTS {
        store.delete(slot)?;
    }
    store.delete(PROTECTION_ACCOUNT)
}

/// Public key only; the private half never crosses into the webview.
#[tauri::command]
pub async fn link_device_public_key(
    secrets: tauri::State<'_, Secrets>,
    lock: tauri::State<'_, crate::phone_lock::PhoneLock>,
) -> Result<String, IdentityError> {
    let policy = lock
        .device_key_policy()
        .map_err(IdentityError::LockDeclaration)?;
    let ready = secrets.ready().await?;
    ready.device(policy).await.map(|kp| to_hex(kp.public()))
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Guard {
    Policy(AccessPolicy),
    /// Face ID only, as an older build wrote the device key; no policy this build writes.
    BiometryOnly,
}

#[cfg(test)]
impl Guard {
    fn requires_user(self) -> bool {
        match self {
            Self::Policy(p) => p.requires_user(),
            Self::BiometryOnly => true,
        }
    }
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryStore {
    entries: std::sync::Mutex<std::collections::HashMap<String, (Vec<u8>, Guard)>>,
    ops: std::sync::Mutex<Vec<StoreOp>>,
    /// Writes under these policies fail, as a protected write does on a device with no passcode.
    refuse: std::sync::Mutex<Vec<AccessPolicy>>,
    /// Every write to this account fails, whatever its policy.
    broken_writes: std::sync::Mutex<Option<&'static str>>,
    /// Every read of this account fails.
    broken_reads: std::sync::Mutex<Option<&'static str>>,
    /// Every delete of this account fails.
    broken_deletes: std::sync::Mutex<Option<&'static str>>,
    /// Writes and deletes past this many stop with [`Crash`] before they land, as a killed app
    /// stops between two Keychain calls.
    crash_after: std::sync::Mutex<Option<usize>>,
    mutations: std::sync::Mutex<usize>,
}

/// The panic a [`MemoryStore`] stops with at its declared crash point.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct Crash;

#[cfg(test)]
impl MemoryStore {
    pub(crate) fn refusing(policy: AccessPolicy) -> Self {
        Self::refusing_all(&[policy])
    }
    pub(crate) fn refusing_all(policies: &[AccessPolicy]) -> Self {
        let store = Self::default();
        store.refuse_writes_under(policies);
        store
    }
    /// Replaces the refused policies; empty mends it.
    pub(crate) fn refuse_writes_under(&self, policies: &[AccessPolicy]) {
        *self.refuse.lock().unwrap() = policies.to_vec();
    }
    /// `None` mends it.
    pub(crate) fn break_writes_to(&self, account: Option<&'static str>) {
        *self.broken_writes.lock().unwrap() = account;
    }
    /// `None` mends it.
    pub(crate) fn break_reads_of(&self, account: Option<&'static str>) {
        *self.broken_reads.lock().unwrap() = account;
    }
    fn reads_broken(&self, account: &str) -> Result<(), IdentityError> {
        match *self.broken_reads.lock().unwrap() {
            Some(broken) if broken == account => Err(IdentityError::Keychain {
                status: crate::phone_lock::ERR_SEC_INTERACTION_NOT_ALLOWED,
            }),
            _ => Ok(()),
        }
    }
    /// An entry as an older build wrote it: Face ID only, and no record of its policy.
    pub(crate) fn put_biometry_only(&self, account: &str, bytes: &[u8]) {
        self.entries
            .lock()
            .unwrap()
            .insert(account.to_owned(), (bytes.to_vec(), Guard::BiometryOnly));
    }
    pub(crate) fn get(&self, account: &str) -> Option<Vec<u8>> {
        self.entries
            .lock()
            .unwrap()
            .get(account)
            .map(|(b, _)| b.clone())
    }
    /// `None` for an absent entry and for one under no policy this build writes.
    pub(crate) fn policy(&self, account: &str) -> Option<AccessPolicy> {
        match self.entries.lock().unwrap().get(account) {
            Some((_, Guard::Policy(p))) => Some(*p),
            _ => None,
        }
    }
    pub(crate) fn ops(&self) -> Vec<StoreOp> {
        self.ops.lock().unwrap().clone()
    }
    fn log(&self, op: StoreOp) {
        self.ops.lock().unwrap().push(op);
    }
    /// `None` mends it.
    pub(crate) fn break_deletes_of(&self, account: Option<&'static str>) {
        *self.broken_deletes.lock().unwrap() = account;
    }
    /// Counts writes and deletes from zero again; `None` never stops.
    pub(crate) fn crash_after(&self, changes: Option<usize>) {
        *self.crash_after.lock().unwrap() = changes;
        *self.mutations.lock().unwrap() = 0;
    }
    /// Writes and deletes since [`Self::crash_after`] last counted from zero.
    pub(crate) fn mutations(&self) -> usize {
        *self.mutations.lock().unwrap()
    }
    fn mutate(&self) {
        let stop = {
            let mut done = self.mutations.lock().unwrap();
            let stop = self.crash_after.lock().unwrap().is_some_and(|n| *done >= n);
            if !stop {
                *done += 1;
            }
            stop
        };
        if stop {
            std::panic::panic_any(Crash);
        }
    }
    /// Every slot holding a device key, with its bytes and what guards it.
    fn copies(&self) -> Vec<(&'static str, Vec<u8>, Guard)> {
        let entries = self.entries.lock().unwrap();
        SLOTS
            .into_iter()
            .filter_map(|slot| entries.get(slot).map(|(b, g)| (slot, b.clone(), *g)))
            .collect()
    }
    fn only_copy(&self) -> Option<(Vec<u8>, Guard)> {
        let copies = self.copies();
        assert!(
            copies.len() <= 1,
            "the device key is held twice: {copies:?}"
        );
        copies.into_iter().next().map(|(_, b, g)| (b, g))
    }
    /// The device key, from whichever slot holds it.
    pub(crate) fn key(&self) -> Option<Vec<u8>> {
        self.only_copy().map(|(b, _)| b)
    }
    /// The device key's policy; `None` when absent or under no policy this build writes.
    pub(crate) fn key_policy(&self) -> Option<AccessPolicy> {
        match self.only_copy() {
            Some((_, Guard::Policy(p))) => Some(p),
            _ => None,
        }
    }
    pub(crate) fn key_is_biometry_only(&self) -> bool {
        matches!(self.only_copy(), Some((_, Guard::BiometryOnly)))
    }
}

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn exists(&self, account: &str) -> Result<bool, IdentityError> {
        self.reads_broken(account)?;
        presence(match self.policy(account) {
            None => -25300,
            Some(policy) if policy.requires_user() => {
                crate::phone_lock::ERR_SEC_INTERACTION_NOT_ALLOWED
            }
            Some(_) => 0,
        })
    }
    fn read(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        self.log(StoreOp::Read(account.to_owned()));
        self.reads_broken(account)?;
        Ok(self.get(account))
    }
    fn read_unprotected(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        self.log(StoreOp::ReadUnprotected(account.to_owned()));
        self.reads_broken(account)?;
        Ok(self
            .entries
            .lock()
            .unwrap()
            .get(account)
            .filter(|(_, g)| !g.requires_user())
            .map(|(b, _)| b.clone()))
    }
    fn write(
        &self,
        account: &str,
        bytes: &[u8],
        policy: AccessPolicy,
    ) -> Result<(), IdentityError> {
        self.log(StoreOp::Write(account.to_owned(), policy));
        self.mutate();
        if self.refuse.lock().unwrap().contains(&policy)
            || *self.broken_writes.lock().unwrap() == Some(account)
        {
            return Err(IdentityError::Keychain { status: -25293 });
        }
        let mut entries = self.entries.lock().unwrap();
        // The Keychain updates data only; an existing entry keeps the policy it was added with.
        let kept = entries
            .get(account)
            .map_or(Guard::Policy(policy), |(_, g)| *g);
        entries.insert(account.to_owned(), (bytes.to_vec(), kept));
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), IdentityError> {
        self.log(StoreOp::Delete(account.to_owned()));
        self.mutate();
        if *self.broken_deletes.lock().unwrap() == Some(account) {
            return Err(IdentityError::Keychain {
                status: crate::phone_lock::ERR_SEC_INTERACTION_NOT_ALLOWED,
            });
        }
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
            AccessPolicy::DevicePasscode,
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

    /// What the real [`Keychain`] hands its platform write for each policy, seen through the host
    /// stub. Every protected policy takes the device passcode and none demands biometry alone, so
    /// a failed or absent Face ID can never lock the owner out of the key. Bits are the
    /// `SecAccessControlCreateFlags` values in the iOS SDK's `SecAccessControl.h`, written out
    /// here rather than read from the code under test.
    #[test]
    fn the_keychain_write_is_handed_each_policys_access_and_none_is_biometry_only() {
        use access::{Accessible, KeychainAccess};
        const USER_PRESENCE: usize = 1 << 0;
        const BIOMETRY_ANY: usize = 1 << 1;
        const BIOMETRY_CURRENT_SET: usize = 1 << 3;
        const DEVICE_PASSCODE: usize = 1 << 4;
        let cases = [
            (
                AccessPolicy::DeviceUnlocked,
                Accessible::WhenUnlockedThisDeviceOnly,
                0,
            ),
            (
                AccessPolicy::UserPresence,
                Accessible::WhenPasscodeSetThisDeviceOnly,
                USER_PRESENCE,
            ),
            (
                AccessPolicy::DevicePasscode,
                Accessible::WhenPasscodeSetThisDeviceOnly,
                DEVICE_PASSCODE,
            ),
        ];
        assert_eq!(cases.map(|(p, _, _)| p), AccessPolicy::ALL);
        for (policy, accessible, flags) in cases {
            keychain::HANDED.with(|h| h.borrow_mut().clear());
            let refused = Keychain.write(ACCOUNT, &[7; KEY_LEN], policy);
            assert!(
                matches!(refused, Err(IdentityError::Unsupported)),
                "{refused:?}"
            );
            let handed = keychain::HANDED.with(|h| h.borrow().clone());
            assert_eq!(handed.len(), 1, "{policy:?}");
            assert_eq!(handed[0].accessible(), accessible, "{policy:?}");
            assert_eq!(handed[0].flags(), flags, "{policy:?}");
            assert_eq!(handed[0], KeychainAccess::for_policy(policy), "{policy:?}");
            assert_eq!(
                flags & (BIOMETRY_ANY | BIOMETRY_CURRENT_SET),
                0,
                "{policy:?} demands biometry"
            );
            assert_eq!(policy.requires_user(), flags != 0, "{policy:?}");
        }
    }

    fn is_ident(c: Option<char>) -> bool {
        c.is_some_and(|c| c.is_alphanumeric() || c == '_')
    }

    /// Comments dropped, every literal blanked to its bare delimiters, and whitespace collapsed,
    /// so a pin reads code and not layout, and nothing written inside a literal (a `//`, a `;`,
    /// a `use`, a name) reaches a check that reads the result.
    fn code_of(source: &str) -> String {
        let chars: Vec<char> = source.chars().collect();
        let at = |i: usize| chars.get(i).copied();
        let mut out = String::with_capacity(source.len());
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            let prev = i.checked_sub(1).and_then(at);
            // `br` and `cr` open raw strings as `r` does; the prefix letter is already in `out`.
            let raw_prefix = !is_ident(prev)
                || (matches!(prev, Some('b' | 'c')) && !is_ident(i.checked_sub(2).and_then(at)));
            if c == '/' && at(i + 1) == Some('/') {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                out.push(' ');
            } else if c == '/' && at(i + 1) == Some('*') {
                // Rust block comments nest.
                let mut depth = 0;
                while i < chars.len() {
                    if chars[i] == '/' && at(i + 1) == Some('*') {
                        depth += 1;
                        i += 2;
                    } else if chars[i] == '*' && at(i + 1) == Some('/') {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                out.push(' ');
            } else if c == 'r' && raw_prefix && {
                let mut j = i + 1;
                while at(j) == Some('#') {
                    j += 1;
                }
                at(j) == Some('"')
            } {
                let mut j = i + 1;
                while at(j) == Some('#') {
                    j += 1;
                }
                let fence = &chars[i + 1..j];
                let close: Vec<char> = std::iter::once('"').chain(fence.iter().copied()).collect();
                out.push('r');
                out.extend(fence);
                out.push_str("\"\"");
                out.extend(fence);
                // Nothing escapes inside a raw string: the first closing fence ends it.
                i = (j + 1..chars.len())
                    .find(|&m| chars[m..].starts_with(&close))
                    .map_or(chars.len(), |m| m + close.len());
            } else if c == '"' {
                out.push_str("\"\"");
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            } else if c == '\'' && (at(i + 1) == Some('\\') || at(i + 2) == Some('\'')) {
                // A char or byte char literal; anything else after a quote is a lifetime or label.
                out.push_str("''");
                i += 1;
                if at(i) == Some('\\') {
                    i += 2;
                }
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else {
                out.push(c);
                i += 1;
            }
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn code_of_drops_comments_and_nothing_inside_a_literal() {
        for (source, code) in [
            ("a // c\nb", "a b"),
            ("a /* x /* y */ z */ b", "a b"),
            ("let s = \"//\"; b", "let s = \"\"; b"),
            ("let s = \"/*\"; b", "let s = \"\"; b"),
            ("let s = \"\\\"//\"; b", "let s = \"\"; b"),
            ("let s = r#\"a \"// b\"#; c", "let s = r#\"\"#; c"),
            ("let s = br\"//\"; c", "let s = br\"\"; c"),
            ("let s = cr\"\\\"; c // d", "let s = cr\"\"; c"),
            ("let q = '\"'; b // c", "let q = ''; b"),
            ("let q = '\\''; b // c", "let q = ''; b"),
            ("fn f<'a>(x: &'a str) // c\n{}", "fn f<'a>(x: &'a str) {}"),
            ("let r#type = 1; // c", "let r#type = 1;"),
            (
                "for x in 0..1 { bar(\"a\") } // c",
                "for x in 0..1 { bar(\"\") }",
            ),
        ] {
            assert_eq!(code_of(source), code, "{source:?}");
        }
    }

    /// Every sequence of up to `len` tokens.
    fn bodies(tokens: &[&str], len: usize) -> Vec<String> {
        let mut all = vec![String::new()];
        let mut last = vec![String::new()];
        for _ in 0..len {
            last = last
                .iter()
                .flat_map(|b| tokens.iter().map(move |t| format!("{b}{t}")))
                .collect();
            all.extend(last.iter().cloned());
        }
        all
    }

    /// Every literal form Rust has (string, byte, C and raw strings under every hash count, char
    /// and byte char) holding every hazard the pin reads for blanks to its bare delimiters, and
    /// the code around it survives whole. Lifetimes and labels are code, never literals.
    #[test]
    fn code_of_blanks_every_literal_form() {
        let hazards = [
            "a",
            "/",
            "*",
            ";",
            "use ",
            "'",
            "#",
            "SecAccessControl::",
            "//",
            "/*",
            "*/",
            "\n",
        ];
        let check = |literal: &str, blank: &str| {
            let source = format!("let s = {literal}; x /* c */ y(); // c\nz");
            assert_eq!(
                code_of(&source),
                format!("let s = {blank}; x y(); z"),
                "{literal:?}"
            );
        };
        let mut checked = 0;
        for prefix in ["", "b", "c"] {
            let escaped = [&hazards[..], &["\\\\", "\\\"", "\\n", "\\'"]].concat();
            for body in bodies(&escaped, 3) {
                check(&format!("{prefix}\"{body}\""), &format!("{prefix}\"\""));
                checked += 1;
            }
        }
        for prefix in ["r", "br", "cr"] {
            for hashes in 0..=2 {
                let fence = "#".repeat(hashes);
                let close = format!("\"{fence}");
                let mut raw = [&hazards[..], &["\\"]].concat();
                if hashes > 0 {
                    raw.push("\"");
                }
                for body in bodies(&raw, 3) {
                    // A body holding its own closing fence is not one literal.
                    if format!("{body}{close}").find(&close) != Some(body.len()) {
                        continue;
                    }
                    check(
                        &format!("{prefix}{fence}\"{body}{close}"),
                        &format!("{prefix}{fence}\"\"{fence}"),
                    );
                    checked += 1;
                }
            }
        }
        for prefix in ["", "b"] {
            let mut chars = vec![
                "a", "/", "*", ";", "\"", "#", "\\'", "\\\\", "\\n", "\\\"", "\\0", "\\x7f",
            ];
            if prefix.is_empty() {
                chars.extend(["\\u{1F600}", "é", "\u{1F600}"]);
            }
            for body in chars {
                check(&format!("{prefix}'{body}'"), &format!("{prefix}''"));
                checked += 1;
            }
        }
        assert!(checked > 20_000, "only {checked} literals were checked");
        for code in [
            "fn f<'a>(x: &'a str) {}",
            "'outer: loop { break 'outer; }",
            "let s: &'static str = x;",
            "impl X<'_> {}",
            "fn f<'a, 'b>() {}",
        ] {
            assert_eq!(code_of(code), code, "{code:?}");
        }
    }

    /// Why the iOS Keychain source breaks the pin on its write, or `None` when it holds.
    fn ios_pin_breach(source: &str) -> Option<String> {
        let code = code_of(source);
        let pinned = code_of(
            "fn protection_mode(accessible: Accessible) -> ProtectionMode {
                match accessible {
                    Accessible::WhenUnlockedThisDeviceOnly => {
                        ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly
                    }
                    Accessible::WhenPasscodeSetThisDeviceOnly => {
                        ProtectionMode::AccessibleWhenPasscodeSetThisDeviceOnly
                    }
                }
            }
            pub fn write(account: &str, bytes: &[u8], access: KeychainAccess) -> Result<(), IdentityError> {
                let mut o = options(account);
                let control = SecAccessControl::create_with_protection(
                    Some(protection_mode(access.accessible())),
                    access.flags(),
                )
                .map_err(status)?;
                o.set_access_control(control);
                set_generic_password_options(bytes, o).map_err(status)
            }",
        );
        let Some(start) = code.find("fn protection_mode(") else {
            return Some("the iOS file has no protection_mode".into());
        };
        let Some(end) = code[start..].find("pub fn delete(").map(|i| start + i) else {
            return Some("the iOS file has no delete after write".into());
        };
        if code[start..end].trim() != pinned {
            return Some(format!(
                "the iOS Keychain write changed:\n{}",
                code[start..end].trim()
            ));
        }

        // Nothing outside the pinned text makes or attaches an access control. An import only
        // names a call and cannot make one, so a statement that is nothing but a path is skipped;
        // one holding anything a path cannot, such as a call's parentheses, is read. Only a
        // statement at the file's top level is one: a `;` inside a bracket ends nothing, and a
        // macro can turn a path-shaped token run into a call.
        let names = [
            "SecAccessControl::",
            "set_access_control",
            "create_with_",
            "set_generic_password",
        ];
        let is_import = |statement: &str| {
            statement
                .trim_start()
                .strip_prefix("use ")
                .is_some_and(|path| {
                    path.chars()
                        .all(|c| c.is_alphanumeric() || " _:{},*".contains(c))
                })
        };
        let outside = format!("{} {}", &code[..start], &code[end..]);
        let mut statements = Vec::new();
        let mut depth = 0usize;
        let mut from = 0;
        for (i, c) in outside.char_indices() {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    let Some(up) = depth.checked_sub(1) else {
                        return Some("the iOS file closes a bracket it never opened".into());
                    };
                    depth = up;
                }
                ';' if depth == 0 => {
                    statements.push(&outside[from..i]);
                    from = i + 1;
                }
                _ => {}
            }
        }
        if depth != 0 {
            return Some("the iOS file leaves a bracket open".into());
        }
        statements.push(&outside[from..]);
        let mut read = Vec::new();
        for statement in statements {
            if !is_import(statement) {
                read.push(statement);
                continue;
            }
            // A watched call imported under another name is called by a name this check never
            // looks for.
            let renames = statement
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|word| word == "as");
            if let Some(name) = names
                .iter()
                .find(|name| renames && statement.contains(name.trim_end_matches(':')))
            {
                return Some(format!("{name} is imported under another name"));
            }
        }
        let outside = read.join(";");
        for name in names {
            // The pinned text holds each name, so a name that can never match is caught here.
            assert!(pinned.contains(name), "{name} is not in the pinned write");
            if outside.contains(name) {
                return Some(format!("{name} is used outside the write"));
            }
        }
        None
    }

    /// The iOS write is the one call no host test can run, so it is pinned as text: it forwards
    /// the access it is handed and chooses nothing. Any edit to it, or any second place in that
    /// file that makes or attaches an access control, goes red here and has to be re-read against
    /// [`access::KeychainAccess`] before the pin moves. It is a tripwire against an honest edit,
    /// not a proof: a text check can always be written around, so the review of that file is
    /// what holds against a deliberate one.
    #[test]
    fn the_ios_keychain_write_forwards_the_access_it_is_handed_and_chooses_nothing() {
        let source = include_str!("keychain_ios.rs");
        assert_eq!(ios_pin_breach(source), None);

        // Positive controls, each a mutant the pin exists to catch: flags chosen in the write,
        // and an access control attached in `options()` behind a comment marker in a string.
        let anchor = "o.set_access_synchronized(Some(false));";
        let hidden = |marker: &str| {
            format!(
                "{anchor}\n    let c = (\"{marker}\", SecAccessControl::create_with_protection(None, 8));\n    \
                 let _ = (\"{marker}\", c.1.map(|c| o.set_access_control(c)));"
            )
        };
        for (mutant, mutated) in [
            (
                "flags chosen in the write",
                source.replacen("access.flags(),", "1 | (1 << 3),", 1),
            ),
            (
                "attached behind \"//\"",
                source.replacen(anchor, &hidden("//"), 1),
            ),
            (
                "attached behind \"/*\"",
                source.replacen(anchor, &hidden("/*"), 1),
            ),
            (
                "attached behind r\"//\"",
                source.replacen(anchor, &hidden("//").replace("(\"//\"", "(r\"//\""), 1),
            ),
            (
                "attached behind \"; use \" in a string",
                source.replacen(
                    anchor,
                    &format!(
                        "{anchor}\n    let c = (\"; use x\", \
                         SecAccessControl::create_with_protection(None, 8));"
                    ),
                    1,
                ),
            ),
            (
                "attached behind a C raw string ending in a backslash",
                source.replacen(
                    anchor,
                    &format!(
                        "{anchor}\n    let c = (cr\"\\\", \"// \", \
                         SecAccessControl::create_with_protection(None, 8));"
                    ),
                    1,
                ),
            ),
            (
                "attached behind a C string",
                source.replacen(
                    anchor,
                    &format!(
                        "{anchor}\n    let c = (c\"\\\"\", \"// \", \
                         SecAccessControl::create_with_protection(None, 8));"
                    ),
                    1,
                ),
            ),
            (
                "made inside a use-shaped macro statement",
                source.replacen(
                    anchor,
                    &format!(
                        "{anchor}\n    m!(; use SecAccessControl::create_with_protection(None, 8));"
                    ),
                    1,
                ),
            ),
            (
                "written through a use-shaped statement inside braces",
                source.replacen(
                    anchor,
                    &format!("{anchor}\n    m! {{ x; use a::set_generic_password_options }};"),
                    1,
                ),
            ),
            (
                "written through an imported alias",
                source
                    .replacen(
                        "use security_framework::item::",
                        "use security_framework::passwords::set_generic_password_options as put;\n\
                         use security_framework::item::",
                        1,
                    )
                    .replacen(
                        anchor,
                        &format!(
                            "{anchor}\n    let _ = put(b\"\", \
                             PasswordOptions::new_generic_password(SERVICE, \"x\"));"
                        ),
                        1,
                    ),
            ),
            (
                "written through an alias inside a grouped import",
                source
                    .replacen(
                        "set_generic_password_options,\n",
                        "set_generic_password_options, set_generic_password_options as put,\n",
                        1,
                    )
                    .replacen(
                        anchor,
                        &format!(
                            "{anchor}\n    let _ = put(b\"\", \
                             PasswordOptions::new_generic_password(SERVICE, \"x\"));"
                        ),
                        1,
                    ),
            ),
        ] {
            assert_ne!(mutated, source, "{mutant}: the mutant did not apply");
            assert!(
                ios_pin_breach(&mutated).is_some(),
                "{mutant}: the pin let it through"
            );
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
        assert_eq!(store.key().as_deref(), Some(&old.private()[..]));
        assert_eq!(store.key_policy(), Some(AccessPolicy::UserPresence));
        assert_eq!(
            store.ops()[before..],
            [
                StoreOp::Read(ACCOUNT.into()),
                StoreOp::Read(ALT_ACCOUNT.into()),
                StoreOp::ReadUnprotected(ACCOUNT.into()),
                StoreOp::ReadUnprotected(PROTECTION_ACCOUNT.into()),
                StoreOp::Delete(PROTECTION_ACCOUNT.into()),
                StoreOp::Delete(ALT_ACCOUNT.into()),
                StoreOp::Write(ALT_ACCOUNT.into(), AccessPolicy::UserPresence),
                StoreOp::Read(ALT_ACCOUNT.into()),
                StoreOp::Delete(ACCOUNT.into()),
                StoreOp::Write(PROTECTION_ACCOUNT.into(), AccessPolicy::DeviceUnlocked),
            ],
            "migration adds a new entry in the other slot, checks it, then removes the old; \
             a plain re-write keeps the old policy"
        );
        assert_eq!(
            store.get(PROTECTION_ACCOUNT).as_deref(),
            Some(&b"user-presence"[..])
        );
        // Already protected: nothing moves again.
        let settled = store.ops().len();
        load_or_create(&store, AccessPolicy::UserPresence).unwrap();
        assert!(!store.ops()[settled..]
            .iter()
            .any(|op| matches!(op, StoreOp::Write(..) | StoreOp::Delete(_))));

        // Guard: a protected write the device refuses leaves the same bytes where they were and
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

        // Guard: a key that reads without the prompt is unprotected, and moves, even under a
        // record that names the chosen method.
        let lying = MemoryStore::default();
        lying
            .write(ACCOUNT, old.private(), AccessPolicy::DeviceUnlocked)
            .unwrap();
        record_protection(&lying, AccessPolicy::UserPresence).unwrap();
        load(&lying, AccessPolicy::UserPresence).unwrap().unwrap();
        assert_eq!(lying.key_policy(), Some(AccessPolicy::UserPresence));
        assert_eq!(lying.key().as_deref(), Some(&old.private()[..]));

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

    fn moved(store: &MemoryStore, from: usize) -> bool {
        store.ops()[from..].iter().any(|op| {
            matches!(op, StoreOp::Write(a, _) | StoreOp::Delete(a) if SLOTS.contains(&a.as_str()))
        })
    }

    /// A protected key read back under another method is re-saved under the one the owner chose
    /// now, in both directions and from a key an older build wrote Face ID only with no record.
    /// Once saved it stays put.
    #[test]
    fn a_protected_key_is_re_saved_under_the_current_method_once() {
        type Seed = fn(&MemoryStore, &[u8]);
        let cases: [(&str, Seed, AccessPolicy); 5] = [
            (
                "user presence to passcode",
                |s, b| {
                    s.write(ACCOUNT, b, AccessPolicy::UserPresence).unwrap();
                    record_protection(s, AccessPolicy::UserPresence).unwrap();
                },
                AccessPolicy::DevicePasscode,
            ),
            (
                "passcode to user presence",
                |s, b| {
                    s.write(ACCOUNT, b, AccessPolicy::DevicePasscode).unwrap();
                    record_protection(s, AccessPolicy::DevicePasscode).unwrap();
                },
                AccessPolicy::UserPresence,
            ),
            (
                "older build, Face ID only, no record",
                |s, b| s.put_biometry_only(ACCOUNT, b),
                AccessPolicy::UserPresence,
            ),
            (
                "older build, Face ID only, to passcode",
                |s, b| s.put_biometry_only(ACCOUNT, b),
                AccessPolicy::DevicePasscode,
            ),
            (
                "a record this build cannot read",
                |s, b| {
                    s.write(ACCOUNT, b, AccessPolicy::UserPresence).unwrap();
                    s.write(
                        PROTECTION_ACCOUNT,
                        b"face-only",
                        AccessPolicy::DeviceUnlocked,
                    )
                    .unwrap();
                },
                AccessPolicy::UserPresence,
            ),
        ];
        for (case, seed, now) in cases {
            let kp = StaticKeypair::generate().unwrap();
            let store = MemoryStore::default();
            seed(&store, kp.private());
            // Precondition: the key starts under something other than `now`, or unrecorded.
            assert!(
                store.key_policy() != Some(now)
                    || recorded_protection(&store).unwrap() != Some(now),
                "{case}"
            );

            let loaded = load(&store, now).unwrap().expect("key present");

            assert_eq!(loaded.public(), kp.public(), "{case}: the key changed");
            assert_eq!(store.key().as_deref(), Some(&kp.private()[..]), "{case}");
            assert_eq!(store.key_policy(), Some(now), "{case}");
            assert!(!store.key_is_biometry_only(), "{case}");
            assert_eq!(recorded_protection(&store).unwrap(), Some(now), "{case}");

            // Settled: the next unlock moves nothing.
            let settled = store.ops().len();
            load(&store, now).unwrap().expect("key present");
            assert!(!moved(&store, settled), "{case}: re-saved twice");
        }

        // Control: a key already under the current method, recorded, is left alone.
        let store = MemoryStore::default();
        let kp = load_or_create(&store, AccessPolicy::DevicePasscode).unwrap();
        let before = store.ops().len();
        let again = load(&store, AccessPolicy::DevicePasscode).unwrap().unwrap();
        assert_eq!(again.public(), kp.public());
        assert!(!moved(&store, before), "a settled key was re-saved");
        assert_eq!(
            store.get(PROTECTION_ACCOUNT).as_deref(),
            Some(&b"device-passcode"[..])
        );
    }

    /// A lock declared off never lowers a protected key on its own; only a prompted unlock with
    /// the lock on re-saves.
    #[test]
    fn a_lock_declared_off_never_re_saves_a_protected_key() {
        let store = MemoryStore::default();
        let kp = load_or_create(&store, AccessPolicy::UserPresence).unwrap();
        let before = store.ops().len();
        let read = load(&store, AccessPolicy::DeviceUnlocked).unwrap().unwrap();
        assert_eq!(read.public(), kp.public());
        assert!(!moved(&store, before));
        assert_eq!(store.policy(ACCOUNT), Some(AccessPolicy::UserPresence));
    }

    /// A move the device refuses leaves the same bytes under the policy the key had, and
    /// reports the refusal; the record never names the method that was refused.
    #[test]
    fn a_refused_re_save_leaves_the_key_under_its_old_protection() {
        let kp = StaticKeypair::generate().unwrap();
        let store = MemoryStore::refusing(AccessPolicy::DevicePasscode);
        store
            .write(ACCOUNT, kp.private(), AccessPolicy::UserPresence)
            .unwrap();
        record_protection(&store, AccessPolicy::UserPresence).unwrap();

        let err = load(&store, AccessPolicy::DevicePasscode).expect_err("refusal reported");

        assert!(matches!(err, IdentityError::Keychain { .. }), "{err}");
        assert_eq!(store.get(ACCOUNT).as_deref(), Some(&kp.private()[..]));
        assert_eq!(store.policy(ACCOUNT), Some(AccessPolicy::UserPresence));
        assert_allowed(
            &store,
            kp.private(),
            &[Guard::Policy(AccessPolicy::UserPresence)],
            "refused",
        );
    }

    fn reported() -> Vec<String> {
        REPORTED.with(|r| std::mem::take(&mut *r.borrow_mut()))
    }

    /// A key that moved, or was made, but whose record would not save still unlocks: the key is
    /// where it belongs, so failing would lock the owner out of it for good. The failure is
    /// logged, and once the Keychain takes the record again the next unlock writes it and then
    /// nothing moves.
    #[test]
    fn a_record_that_will_not_save_never_fails_the_unlock_and_is_written_next_time() {
        type Seed = fn(&MemoryStore, &[u8]);
        let cases: [(&str, Seed, AccessPolicy); 3] = [
            (
                "older build, Face ID only, no record",
                |s, b| s.put_biometry_only(ACCOUNT, b),
                AccessPolicy::UserPresence,
            ),
            (
                "user presence to passcode, the record left stale",
                |s, b| {
                    s.write(ACCOUNT, b, AccessPolicy::UserPresence).unwrap();
                    record_protection(s, AccessPolicy::UserPresence).unwrap();
                },
                AccessPolicy::DevicePasscode,
            ),
            (
                "an unprotected key moved under the lock",
                |s, b| s.write(ACCOUNT, b, AccessPolicy::DeviceUnlocked).unwrap(),
                AccessPolicy::UserPresence,
            ),
        ];
        for (case, seed, now) in cases {
            let kp = StaticKeypair::generate().unwrap();
            let store = MemoryStore::default();
            seed(&store, kp.private());
            store.break_writes_to(Some(PROTECTION_ACCOUNT));
            reported();

            for unlock in 0..3 {
                let loaded = load(&store, now)
                    .unwrap_or_else(|e| panic!("{case}: unlock {unlock} failed: {e}"))
                    .expect("key present");
                assert_eq!(loaded.public(), kp.public(), "{case}");
                assert_eq!(store.key_policy(), Some(now), "{case}");
                assert_eq!(store.key().as_deref(), Some(&kp.private()[..]), "{case}");
                let logged = reported();
                assert!(
                    logged.iter().any(|m| m.contains("was not")),
                    "{case}: unlock {unlock} logged nothing: {logged:?}"
                );
            }

            store.break_writes_to(None);
            load(&store, now).unwrap().expect("key present");
            assert_eq!(recorded_protection(&store).unwrap(), Some(now), "{case}");
            let settled = store.ops().len();
            load(&store, now).unwrap().expect("key present");
            assert!(
                !moved(&store, settled),
                "{case}: moved after the record landed"
            );
            assert!(reported().is_empty(), "{case}");
        }

        // A new key whose record will not save is still handed back, and the first unlock
        // writes the record.
        let store = MemoryStore::default();
        store.break_writes_to(Some(PROTECTION_ACCOUNT));
        let kp = load_or_create(&store, AccessPolicy::UserPresence).expect("the key was made");
        assert_eq!(store.policy(ACCOUNT), Some(AccessPolicy::UserPresence));
        assert!(!reported().is_empty(), "the failed record was not logged");
        store.break_writes_to(None);
        let again = load(&store, AccessPolicy::UserPresence).unwrap().unwrap();
        assert_eq!(again.public(), kp.public());
        assert_eq!(
            recorded_protection(&store).unwrap(),
            Some(AccessPolicy::UserPresence)
        );

        // A record that cannot be read is an unknown one, never a locked phone.
        let store = MemoryStore::default();
        let kp = load_or_create(&store, AccessPolicy::DevicePasscode).unwrap();
        store.break_reads_of(Some(PROTECTION_ACCOUNT));
        reported();
        let read = load(&store, AccessPolicy::DevicePasscode)
            .expect("an unreadable record failed the unlock")
            .unwrap();
        assert_eq!(read.public(), kp.public());
        assert_eq!(store.key_policy(), Some(AccessPolicy::DevicePasscode));
        assert!(
            reported().iter().any(|m| m.contains("could not be read")),
            "the unreadable record was not logged"
        );
    }

    /// Forgetting the link takes the record with the key, from either slot and from both, so no
    /// key or record outlives the link.
    #[test]
    fn forget_removes_the_key_and_its_record() {
        type Seed = fn(&MemoryStore);
        let cases: [(&str, Seed); 3] = [
            ("first slot", |s| {
                load_or_create(s, AccessPolicy::UserPresence).unwrap();
            }),
            ("moved to the other slot", |s| {
                load_or_create(s, AccessPolicy::UserPresence).unwrap();
                load(s, AccessPolicy::DevicePasscode).unwrap().unwrap();
            }),
            ("both slots, a move cut short", |s| {
                let kp = load_or_create(s, AccessPolicy::UserPresence).unwrap();
                s.write(ALT_ACCOUNT, kp.private(), AccessPolicy::DevicePasscode)
                    .unwrap();
            }),
        ];
        for (case, seed) in cases {
            let store = MemoryStore::default();
            seed(&store);
            assert!(!store.copies().is_empty(), "{case}: precondition");
            assert!(
                store.get(PROTECTION_ACCOUNT).is_some(),
                "{case}: precondition"
            );
            forget(&store).unwrap();
            assert!(store.copies().is_empty(), "{case}");
            assert_eq!(store.get(PROTECTION_ACCOUNT), None, "{case}");
        }
    }

    /// Every policy has its own record spelling, and each reads back as itself.
    #[test]
    fn every_policy_record_reads_back_as_itself() {
        for policy in AccessPolicy::ALL {
            let store = MemoryStore::default();
            record_protection(&store, policy).unwrap();
            assert_eq!(recorded_protection(&store).unwrap(), Some(policy));
        }
        let spellings: std::collections::HashSet<&[u8]> =
            AccessPolicy::ALL.iter().map(|p| p.record()).collect();
        assert_eq!(spellings.len(), AccessPolicy::ALL.len());
    }

    /// The record as stored, read without the code under test.
    fn record_of(store: &MemoryStore) -> Option<AccessPolicy> {
        let stored = store.get(PROTECTION_ACCOUNT)?;
        AccessPolicy::ALL
            .into_iter()
            .find(|p| p.record() == stored.as_slice())
    }

    /// The owner's rule, read off the store at one instant: the key is held at least once, every
    /// copy is the key and sits under a method in `allowed`, and a record names only the method
    /// every copy is under.
    fn assert_allowed(store: &MemoryStore, key: &[u8], allowed: &[Guard], at: &str) {
        let copies = store.copies();
        assert!(!copies.is_empty(), "{at}: no copy of the key is left");
        for (slot, bytes, guard) in &copies {
            assert_eq!(bytes.as_slice(), key, "{at}: {slot} holds another key");
            assert!(
                allowed.contains(guard),
                "{at}: {slot} is under {guard:?}, allowed {allowed:?}"
            );
        }
        if let Some(recorded) = record_of(store) {
            assert!(
                copies.iter().all(|(_, _, g)| *g == Guard::Policy(recorded)),
                "{at}: the record says {recorded:?} but the key is {copies:?}"
            );
        }
    }

    fn stopped(run: impl FnOnce()) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
            .is_err_and(|payload| payload.is::<Crash>())
    }

    /// A record naming the method a key left would make choosing that method again a no-op, so
    /// the key would stay under the other one for good. A record that will not save therefore
    /// leaves none, and one that will not even clear keeps the key where the record says.
    #[test]
    fn a_record_that_failed_to_save_never_names_a_method_the_key_left() {
        use AccessPolicy::{DevicePasscode, UserPresence};
        let store = MemoryStore::default();
        let kp = load_or_create(&store, DevicePasscode).unwrap();
        store.break_writes_to(Some(PROTECTION_ACCOUNT));

        load(&store, UserPresence).unwrap().expect("key present");
        assert_eq!(store.key_policy(), Some(UserPresence));
        assert_eq!(
            record_of(&store),
            None,
            "the record still names a method the key left"
        );

        store.break_writes_to(None);
        let back = load(&store, DevicePasscode).unwrap().expect("key present");
        assert_eq!(back.public(), kp.public());
        assert_eq!(
            store.key_policy(),
            Some(DevicePasscode),
            "passcode only was chosen and the key still opens by Face ID"
        );
        assert_eq!(record_of(&store), Some(DevicePasscode));

        // A record that cannot even be cleared: the key does not move, so the record stays true.
        let store = MemoryStore::default();
        let kp = load_or_create(&store, DevicePasscode).unwrap();
        store.break_writes_to(Some(PROTECTION_ACCOUNT));
        store.break_deletes_of(Some(PROTECTION_ACCOUNT));
        reported();
        let read = load(&store, UserPresence)
            .expect("bookkeeping failed the unlock")
            .expect("key present");
        assert_eq!(read.public(), kp.public());
        assert_eq!(store.key_policy(), Some(DevicePasscode));
        assert_eq!(record_of(&store), Some(DevicePasscode));
        assert!(!reported().is_empty(), "the skipped move was not logged");
    }

    /// A move the device refuses leaves the key exactly where it was: never under a third
    /// method, never unprotected, and with no record naming the method that was refused.
    #[test]
    fn a_refused_move_leaves_the_key_under_the_method_it_had() {
        use AccessPolicy::{DevicePasscode, DeviceUnlocked, UserPresence};
        type Seed = fn(&MemoryStore, &[u8]);
        let cases: [(&str, Seed, Guard, AccessPolicy); 8] = [
            (
                "user presence, a record the Keychain will not read",
                |s, b| {
                    s.write(ACCOUNT, b, UserPresence).unwrap();
                    record_protection(s, UserPresence).unwrap();
                    s.break_reads_of(Some(PROTECTION_ACCOUNT));
                },
                Guard::Policy(UserPresence),
                DevicePasscode,
            ),
            (
                "passcode only, no record",
                |s, b| s.write(ACCOUNT, b, DevicePasscode).unwrap(),
                Guard::Policy(DevicePasscode),
                DevicePasscode,
            ),
            (
                "older build, Face ID only, to passcode",
                |s, b| s.put_biometry_only(ACCOUNT, b),
                Guard::BiometryOnly,
                DevicePasscode,
            ),
            (
                "older build, Face ID only, to user presence",
                |s, b| s.put_biometry_only(ACCOUNT, b),
                Guard::BiometryOnly,
                UserPresence,
            ),
            (
                "user presence, no record",
                |s, b| s.write(ACCOUNT, b, UserPresence).unwrap(),
                Guard::Policy(UserPresence),
                DevicePasscode,
            ),
            (
                "user presence, a record this build cannot read",
                |s, b| {
                    s.write(ACCOUNT, b, UserPresence).unwrap();
                    s.write(PROTECTION_ACCOUNT, b"face-only", DeviceUnlocked)
                        .unwrap();
                },
                Guard::Policy(UserPresence),
                DevicePasscode,
            ),
            (
                "user presence, a record wrongly saying none",
                |s, b| {
                    s.write(ACCOUNT, b, UserPresence).unwrap();
                    record_protection(s, DeviceUnlocked).unwrap();
                },
                Guard::Policy(UserPresence),
                DevicePasscode,
            ),
            (
                "unprotected, to user presence",
                |s, b| s.write(ACCOUNT, b, DeviceUnlocked).unwrap(),
                Guard::Policy(DeviceUnlocked),
                UserPresence,
            ),
        ];
        for (case, seed, had, chosen) in cases {
            let kp = StaticKeypair::generate().unwrap();
            let store = MemoryStore::default();
            seed(&store, kp.private());
            store.refuse_writes_under(&[chosen]);
            let before = store.ops().len();

            let err = load(&store, chosen).expect_err("refusal reported");

            assert!(
                matches!(err, IdentityError::Keychain { .. }),
                "{case}: {err}"
            );
            assert_allowed(&store, kp.private(), &[had], case);
            assert_eq!(store.copies().len(), 1, "{case}");
            for op in &store.ops()[before..] {
                if let StoreOp::Write(account, policy) = op {
                    assert!(
                        !SLOTS.contains(&account.as_str()) || *policy == chosen,
                        "{case}: the key was written under {policy:?}"
                    );
                }
            }
        }

        // Every protected method refused: the key stays as it was, never written unprotected.
        let kp = StaticKeypair::generate().unwrap();
        let store = MemoryStore::refusing_all(&[UserPresence, DevicePasscode]);
        store.put_biometry_only(ACCOUNT, kp.private());
        let err = load(&store, UserPresence).expect_err("refusal reported");
        assert!(matches!(err, IdentityError::Keychain { .. }), "{err}");
        assert_allowed(&store, kp.private(), &[Guard::BiometryOnly], "all refused");
        assert!(!store.ops().iter().any(
            |op| matches!(op, StoreOp::Write(a, DeviceUnlocked) if SLOTS.contains(&a.as_str()))
        ));
    }

    /// A copy that does not read back is taken away again and the key stays where it was; a
    /// failed read-back never leaves the key under a method nobody checked.
    #[test]
    fn a_move_that_does_not_read_back_is_rolled_back() {
        use AccessPolicy::{DevicePasscode, UserPresence};
        let kp = StaticKeypair::generate().unwrap();
        let store = MemoryStore::default();
        store.write(ACCOUNT, kp.private(), UserPresence).unwrap();
        record_protection(&store, UserPresence).unwrap();
        store.break_reads_of(Some(ALT_ACCOUNT));

        let err = load(&store, DevicePasscode).expect_err("read-back failure reported");

        assert!(matches!(err, IdentityError::Keychain { .. }), "{err}");
        store.break_reads_of(None);
        assert_allowed(
            &store,
            kp.private(),
            &[Guard::Policy(UserPresence)],
            "rolled back",
        );
        assert_eq!(store.get(ALT_ACCOUNT), None, "the unchecked copy stayed");

        // Bytes that come back different are the same failure.
        struct Garbling(MemoryStore);
        impl SecretStore for Garbling {
            fn exists(&self, account: &str) -> Result<bool, IdentityError> {
                self.0.exists(account)
            }
            fn read(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
                let read = self.0.read(account)?;
                Ok(if account == ALT_ACCOUNT {
                    read.map(|mut b| {
                        b[0] ^= 1;
                        b
                    })
                } else {
                    read
                })
            }
            fn read_unprotected(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
                self.0.read_unprotected(account)
            }
            fn write(
                &self,
                account: &str,
                bytes: &[u8],
                policy: AccessPolicy,
            ) -> Result<(), IdentityError> {
                self.0.write(account, bytes, policy)
            }
            fn delete(&self, account: &str) -> Result<(), IdentityError> {
                self.0.delete(account)
            }
        }
        let garbling = Garbling(MemoryStore::default());
        garbling
            .0
            .write(ACCOUNT, kp.private(), UserPresence)
            .unwrap();
        let err = load(&garbling, DevicePasscode).expect_err("mismatch reported");
        assert!(matches!(err, IdentityError::ReadBack), "{err}");
        assert_allowed(
            &garbling.0,
            kp.private(),
            &[Guard::Policy(UserPresence)],
            "garbled",
        );
        assert_eq!(garbling.0.get(ALT_ACCOUNT), None);
    }

    /// The old copy that will not delete leaves two copies, both allowed; the unlock still opens
    /// and the next one settles on one copy under the chosen method.
    #[test]
    fn an_old_copy_that_will_not_delete_is_settled_by_the_next_unlock() {
        use AccessPolicy::{DevicePasscode, UserPresence};
        let kp = StaticKeypair::generate().unwrap();
        let store = MemoryStore::default();
        store.write(ACCOUNT, kp.private(), UserPresence).unwrap();
        record_protection(&store, UserPresence).unwrap();
        store.break_deletes_of(Some(ACCOUNT));
        reported();

        let read = load(&store, DevicePasscode)
            .expect("bookkeeping failed the unlock")
            .expect("key present");

        assert_eq!(read.public(), kp.public());
        let allowed = [Guard::Policy(UserPresence), Guard::Policy(DevicePasscode)];
        assert_allowed(&store, kp.private(), &allowed, "delete refused");
        assert!(!reported().is_empty(), "the kept copy was not logged");

        store.break_deletes_of(None);
        load(&store, DevicePasscode).unwrap().expect("key present");
        assert_eq!(store.key_policy(), Some(DevicePasscode));
        assert_eq!(record_of(&store), Some(DevicePasscode));
    }

    /// Two copies are a move cut short. Settling them never lowers the key, even with the lock
    /// declared off, and a copy that will not delete is never written over, since a re-write
    /// keeps that copy's own method.
    #[test]
    fn an_interrupted_move_is_settled_without_lowering_the_key() {
        use AccessPolicy::{DevicePasscode, DeviceUnlocked, UserPresence};
        let kp = StaticKeypair::generate().unwrap();

        // Unprotected and protected copies: the protected one stays, whichever slot holds it.
        for (open, shut) in [(ACCOUNT, ALT_ACCOUNT), (ALT_ACCOUNT, ACCOUNT)] {
            let store = MemoryStore::default();
            store.write(open, kp.private(), DeviceUnlocked).unwrap();
            store.write(shut, kp.private(), UserPresence).unwrap();
            let read = load(&store, DeviceUnlocked).unwrap().expect("key present");
            assert_eq!(read.public(), kp.public());
            assert_eq!(store.key_policy(), Some(UserPresence), "{open} kept");
        }

        // The copy to drop will not delete: both stay, and the key is not moved into it.
        let store = MemoryStore::default();
        store.write(ACCOUNT, kp.private(), UserPresence).unwrap();
        store
            .write(ALT_ACCOUNT, kp.private(), DevicePasscode)
            .unwrap();
        store.break_deletes_of(Some(ALT_ACCOUNT));
        reported();
        let read = load(&store, UserPresence)
            .expect("bookkeeping failed the unlock")
            .expect("key present");
        assert_eq!(read.public(), kp.public());
        assert_allowed(
            &store,
            kp.private(),
            &[Guard::Policy(UserPresence), Guard::Policy(DevicePasscode)],
            "undeletable copy",
        );
        assert!(!reported().is_empty(), "the kept copy was not logged");
        store.break_deletes_of(None);
        load(&store, UserPresence).unwrap().expect("key present");
        assert_eq!(store.key_policy(), Some(UserPresence));
        assert_eq!(record_of(&store), Some(UserPresence));
    }

    /// Two copies that differ are no interrupted move; neither is thrown away on a guess.
    #[test]
    fn two_different_keys_are_reported_and_both_kept() {
        let (a, b) = (
            StaticKeypair::generate().unwrap(),
            StaticKeypair::generate().unwrap(),
        );
        let store = MemoryStore::default();
        store
            .write(ACCOUNT, a.private(), AccessPolicy::UserPresence)
            .unwrap();
        store
            .write(ALT_ACCOUNT, b.private(), AccessPolicy::UserPresence)
            .unwrap();
        for policy in AccessPolicy::ALL {
            let err = load(&store, policy).expect_err("two keys reported");
            assert!(matches!(err, IdentityError::TwoKeys), "{policy:?}: {err}");
            assert_eq!(store.get(ACCOUNT).as_deref(), Some(&a.private()[..]));
            assert_eq!(store.get(ALT_ACCOUNT).as_deref(), Some(&b.private()[..]));
        }
    }

    /// A move stopped after any number of Keychain changes, as a killed app stops, leaves the
    /// key readable under the method it had or the one chosen, with no record naming anything
    /// else; the next unlock, under either method, finishes with one copy under that method.
    #[test]
    fn a_move_stopped_at_any_step_leaves_a_readable_key_under_an_allowed_method() {
        use AccessPolicy::{DevicePasscode, DeviceUnlocked, UserPresence};
        type Seed = fn(&MemoryStore, &[u8]);
        let cases: [(&str, Seed, Guard, AccessPolicy); 5] = [
            (
                "user presence to passcode",
                |s, b| {
                    s.write(ACCOUNT, b, UserPresence).unwrap();
                    record_protection(s, UserPresence).unwrap();
                },
                Guard::Policy(UserPresence),
                DevicePasscode,
            ),
            (
                "passcode to user presence, from the other slot",
                |s, b| {
                    s.write(ALT_ACCOUNT, b, DevicePasscode).unwrap();
                    record_protection(s, DevicePasscode).unwrap();
                },
                Guard::Policy(DevicePasscode),
                UserPresence,
            ),
            (
                "passcode, no record",
                |s, b| s.write(ACCOUNT, b, DevicePasscode).unwrap(),
                Guard::Policy(DevicePasscode),
                DevicePasscode,
            ),
            (
                "unprotected to user presence",
                |s, b| s.write(ACCOUNT, b, DeviceUnlocked).unwrap(),
                Guard::Policy(DeviceUnlocked),
                UserPresence,
            ),
            (
                "older build, Face ID only, to passcode",
                |s, b| s.put_biometry_only(ACCOUNT, b),
                Guard::BiometryOnly,
                DevicePasscode,
            ),
        ];
        for (case, seed, had, chosen) in cases {
            let kp = StaticKeypair::generate().unwrap();
            let seeded = || {
                let store = MemoryStore::default();
                seed(&store, kp.private());
                store
            };
            let whole = seeded();
            whole.crash_after(None);
            load(&whole, chosen).unwrap().expect("key present");
            let changes = whole.mutations();
            assert!(changes >= 3, "{case}: the move made {changes} changes");
            assert_eq!(whole.key_policy(), Some(chosen), "{case}");

            let mut relaunch = vec![chosen];
            if let Guard::Policy(p) = had {
                if p.requires_user() && p != chosen {
                    relaunch.push(p);
                }
            }
            for step in 0..changes {
                for &next in &relaunch {
                    let at = format!("{case}, stopped after {step} of {changes}, then {next:?}");
                    let store = seeded();
                    store.crash_after(Some(step));
                    assert!(
                        stopped(|| {
                            let _ = load(&store, chosen);
                        }),
                        "{at}: it did not stop"
                    );
                    assert_allowed(&store, kp.private(), &[had, Guard::Policy(chosen)], &at);

                    store.crash_after(None);
                    let read = load(&store, next)
                        .unwrap_or_else(|e| panic!("{at}: {e}"))
                        .expect("key present");
                    assert_eq!(read.public(), kp.public(), "{at}");
                    assert_eq!(store.copies().len(), 1, "{at}");
                    assert_eq!(store.key_policy(), Some(next), "{at}");
                    assert_eq!(record_of(&store), Some(next), "{at}");
                    let settled = store.ops().len();
                    load(&store, next).unwrap().expect("key present");
                    assert!(!moved(&store, settled), "{at}: moved again");
                }
            }
        }
    }

    /// A first save stopped at any step leaves no record naming a method the key is not under,
    /// including a record an earlier key left behind; the relaunch reads the saved key, or makes
    /// one when none landed.
    #[test]
    fn a_first_save_stopped_at_any_step_leaves_no_record_that_lies() {
        use AccessPolicy::{DevicePasscode, UserPresence};
        for chosen in [UserPresence, DevicePasscode] {
            let left = if chosen == UserPresence {
                DevicePasscode
            } else {
                UserPresence
            };
            let seeded = || {
                let store = MemoryStore::default();
                record_protection(&store, left).unwrap();
                store
            };
            let whole = seeded();
            whole.crash_after(None);
            load_or_create(&whole, chosen).unwrap();
            let changes = whole.mutations();
            assert_eq!(record_of(&whole), Some(chosen));
            for step in 0..changes {
                let at = format!("{chosen:?}, stopped after {step} of {changes}");
                let store = seeded();
                store.crash_after(Some(step));
                assert!(
                    stopped(|| {
                        let _ = load_or_create(&store, chosen);
                    }),
                    "{at}: it did not stop"
                );
                let saved = store.copies().first().map(|(_, b, _)| b.clone());
                if let Some(saved) = &saved {
                    assert_allowed(&store, saved, &[Guard::Policy(chosen)], &at);
                }

                store.crash_after(None);
                let kp = load_or_create(&store, chosen).unwrap_or_else(|e| panic!("{at}: {e}"));
                if let Some(saved) = saved {
                    assert_eq!(kp.private(), &saved[..], "{at}: the saved key was replaced");
                }
                assert_eq!(store.key_policy(), Some(chosen), "{at}");
                assert_eq!(record_of(&store), Some(chosen), "{at}");
            }
        }
    }
}
