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

/// Serializes load-or-create so two concurrent first calls cannot both generate; the later
/// write would otherwise overwrite the earlier key via the Keychain's update-on-duplicate.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Where the link's secrets live, one entry per account under [`SERVICE`]. The seam exists so
/// host tests run the link commands against memory; the real store is the iOS Keychain.
pub trait SecretStore: Send + Sync {
    fn read(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError>;
    fn write(&self, account: &str, bytes: &[u8]) -> Result<(), IdentityError>;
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
    fn write(&self, account: &str, bytes: &[u8]) -> Result<(), IdentityError> {
        keychain::write(account, bytes)
    }
    fn delete(&self, account: &str) -> Result<(), IdentityError> {
        keychain::delete(account)
    }
}

#[cfg(target_os = "ios")]
mod keychain {
    use super::{IdentityError, SERVICE};
    use security_framework::access_control::{ProtectionMode, SecAccessControl};
    use security_framework::passwords::{
        delete_generic_password_options, generic_password, set_generic_password_options,
        PasswordOptions,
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

    pub fn write(account: &str, bytes: &[u8]) -> Result<(), IdentityError> {
        let mut o = options(account);
        // ThisDeviceOnly: excluded from backups and device migration; readable only unlocked.
        let access = SecAccessControl::create_with_protection(
            Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly),
            0,
        )
        .map_err(status)?;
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
    use super::IdentityError;
    pub fn read(_: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        Err(IdentityError::Unsupported)
    }
    pub fn write(_: &str, _: &[u8]) -> Result<(), IdentityError> {
        Err(IdentityError::Unsupported)
    }
    pub fn delete(_: &str) -> Result<(), IdentityError> {
        Err(IdentityError::Unsupported)
    }
}

/// Loads the device key, generating and storing it on first use only.
pub fn load_or_create(store: &dyn SecretStore) -> Result<StaticKeypair, IdentityError> {
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(stored) = store.read(ACCOUNT)? {
        return decode(&stored);
    }
    let kp = StaticKeypair::generate().map_err(IdentityError::Crypto)?;
    store.write(ACCOUNT, kp.private())?;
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
pub fn link_device_public_key(secrets: tauri::State<'_, Secrets>) -> Result<String, IdentityError> {
    load_or_create(secrets.0.as_ref()).map(|kp| to_hex(kp.public()))
}

/// Host-test stand-in for the Keychain.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryStore(std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>);

#[cfg(test)]
impl MemoryStore {
    pub(crate) fn get(&self, account: &str) -> Option<Vec<u8>> {
        self.0.lock().unwrap().get(account).cloned()
    }
}

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn read(&self, account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
        Ok(self.get(account))
    }
    fn write(&self, account: &str, bytes: &[u8]) -> Result<(), IdentityError> {
        self.0
            .lock()
            .unwrap()
            .insert(account.to_owned(), bytes.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), IdentityError> {
        self.0.lock().unwrap().remove(account);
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
}
