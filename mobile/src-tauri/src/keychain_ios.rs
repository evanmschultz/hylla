//! The iOS Keychain calls behind [`super::Keychain`]. No host test can run them, so they choose
//! nothing: every protection decision is made in [`super::access`] and forwarded as it is, and a
//! host test pins the write text so it cannot start choosing.

use super::access::{Accessible, KeychainAccess};
use super::{AccessPolicy, IdentityError, SERVICE};
use security_framework::access_control::{ProtectionMode, SecAccessControl};
use security_framework::item::{ItemClass, ItemSearchOptions, SearchResult};
use security_framework::passwords::{
    delete_generic_password_options, generic_password, set_generic_password_options,
    AccessControlOptions, PasswordOptions,
};

/// Security.framework's `errSecItemNotFound`; restated because security-framework-sys is not a
/// direct dependency of this shell.
#[allow(non_upper_case_globals)]
const errSecItemNotFound: i32 = -25300;

// The bits host tests pin are the SDK's own.
const _: () = assert!(
    KeychainAccess::for_policy(AccessPolicy::UserPresence).flags()
        == AccessControlOptions::USER_PRESENCE.bits()
);
const _: () = assert!(
    KeychainAccess::for_policy(AccessPolicy::DevicePasscode).flags()
        == AccessControlOptions::DEVICE_PASSCODE.bits()
);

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

/// No data crosses the bridge. The separate migration probe below really
/// does want Skip: it asks whether bytes are readable *without* a prompt.
pub fn exists(account: &str) -> Result<bool, IdentityError> {
    use std::ffi::{c_char, CString};
    extern "C" {
        fn hylla_key_presence(service: *const c_char, account: *const c_char) -> i32;
    }
    let name = |s: &str| CString::new(s).map_err(|_| IdentityError::UnexpectedKeychainResult);
    let service = name(SERVICE)?;
    let account = name(account)?;
    // SAFETY: both UTF-8 C strings live through this synchronous query.
    super::presence(unsafe { hylla_key_presence(service.as_ptr(), account.as_ptr()) })
}

/// `kSecUseAuthenticationUISkip` (via `skip_authenticated_items`) silently skips every item that
/// would need UI, so a protected entry reads as absent instead of prompting.
pub fn read_unprotected(account: &str) -> Result<Option<Vec<u8>>, IdentityError> {
    let found = ItemSearchOptions::new()
        .class(ItemClass::generic_password())
        .service(SERVICE)
        .account(account)
        .load_data(true)
        .skip_authenticated_items(true)
        .search();
    match found {
        Ok(mut results) => match (results.pop(), results.len()) {
            (None, _) => Ok(None),
            (Some(SearchResult::Data(bytes)), 0) => Ok(Some(bytes)),
            _ => Err(IdentityError::UnexpectedKeychainResult),
        },
        Err(e) if e.code() == errSecItemNotFound => Ok(None),
        Err(e) => Err(status(e)),
    }
}

fn protection_mode(accessible: Accessible) -> ProtectionMode {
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
}

pub fn delete(account: &str) -> Result<(), IdentityError> {
    match delete_generic_password_options(options(account)) {
        Ok(()) => Ok(()),
        Err(e) if e.code() == errSecItemNotFound => Ok(()),
        Err(e) => Err(status(e)),
    }
}
