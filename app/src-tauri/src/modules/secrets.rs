//! Secret storage with platform-appropriate backends.
//!
//! - macOS: macOS Keychain (via `keyring` crate)
//! - Windows: Credential Manager (via `keyring` crate)
//! - Linux: a file in the app's local data dir, mode 0600. The default
//!   `keyring` backend on Linux is the Secret Service over D-Bus, which
//!   silently fails on systems without gnome-keyring/kwallet (and on the
//!   "login" collection not being created). For an open-source desktop
//!   app shipped via AppImage/deb/rpm, we cannot assume a keyring daemon
//!   exists. The file backend is the same approach Brave/Chromium fall
//!   back to in that scenario; user-only file permissions provide the
//!   isolation the secret-service collection would have otherwise.
//!
//! The frontend talks to `secrets_get`, `secrets_set`, `secrets_delete`,
//! and `secrets_get_all` — no platform branching in JS. None is registered
//! while the in-app AI chat is off: it is the only reader of these keys.
//!
//! All commands take `&AppHandle` so we can resolve the data directory
//! once via Tauri's path API.

use std::sync::Mutex;

use tauri::AppHandle;

#[cfg(target_os = "linux")]
use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use tauri::Manager;

#[derive(Default)]
pub struct SecretsState {
    #[cfg(target_os = "linux")]
    cache: Mutex<Option<HashMap<String, String>>>,
    #[cfg(not(target_os = "linux"))]
    _phantom: Mutex<()>,
}

#[cfg(target_os = "linux")]
pub(crate) fn key(service: &str, account: &str) -> String {
    format!("{}::{}", service, account)
}

#[cfg(target_os = "linux")]
fn store_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("secrets.json"))
}

#[cfg(target_os = "linux")]
fn read_store(app: &AppHandle) -> Result<HashMap<String, String>, String> {
    read_store_at(&store_path(app)?)
}

#[cfg(target_os = "linux")]
pub(crate) fn read_store_at(path: &std::path::Path) -> Result<HashMap<String, String>, String> {
    if !path.exists() {
        return Ok(HashMap::new());
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice::<HashMap<String, String>>(&bytes).map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn write_store(app: &AppHandle, map: &HashMap<String, String>) -> Result<(), String> {
    write_store_at(&store_path(app)?, map)
}

#[cfg(target_os = "linux")]
pub(crate) fn write_store_at(
    path: &std::path::Path,
    map: &HashMap<String, String>,
) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec(map).map_err(|e| e.to_string())?;

    // 0600: only the owning user can read or write the secrets file.
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    f.write_all(&bytes).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn with_store<F, R>(app: &AppHandle, state: &SecretsState, f: F) -> Result<R, String>
where
    F: FnOnce(&mut HashMap<String, String>) -> R,
{
    let mut guard = state.cache.lock().map_err(|e| e.to_string())?;
    if guard.is_none() {
        *guard = Some(read_store(app)?);
    }
    let map = guard.as_mut().expect("cache initialized above");
    Ok(f(map))
}

#[cfg(not(target_os = "linux"))]
fn native_service(launch_identity: &str, requested_service: &str) -> String {
    if launch_identity.starts_with("app.hylla.test.") {
        // The byte length keeps identity/service boundaries distinct even with delimiters.
        format!(
            "{}:{launch_identity}:{requested_service}",
            launch_identity.len()
        )
    } else {
        // Explicit encoded test names remain valid production requests; release decision:
        // card keychain-test-service-name-collision-edge-2026-11-08.
        requested_service.to_owned()
    }
}

#[cfg(not(target_os = "linux"))]
fn entry(service: &str, account: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(service, account).map_err(|e| e.to_string())
}

/// `None` means "no such item"; every other failure is an `Err`, so a locked
/// or broken keychain never reads as "no key saved".
#[cfg(not(target_os = "linux"))]
fn stored_password(result: Result<String, keyring::Error>) -> Result<Option<String>, String> {
    match result {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

#[cfg(not(target_os = "linux"))]
fn read_password(service: &str, account: &str) -> Result<Option<String>, String> {
    stored_password(entry(service, account)?.get_password())
}

/// One unreadable account fails the whole batch: a partial answer would show
/// the unread slots as "no key saved".
#[cfg(not(target_os = "linux"))]
fn read_all(
    accounts: &[String],
    mut read: impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Vec<Option<String>>, String> {
    accounts.iter().map(|a| read(a)).collect()
}

#[tauri::command]
pub async fn secrets_get(
    app: AppHandle,
    state: tauri::State<'_, SecretsState>,
    service: String,
    account: String,
) -> Result<Option<String>, String> {
    #[cfg(target_os = "linux")]
    {
        let _ = state; // capture
        let key = key(&service, &account);
        with_store(&app, &state, |m| m.get(&key).cloned())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = state;
        let identity = crate::focus::launch_identity(&app.config().identifier);
        let service = native_service(&identity, &service);
        read_password(&service, &account)
    }
}

#[tauri::command]
pub async fn secrets_set(
    app: AppHandle,
    state: tauri::State<'_, SecretsState>,
    service: String,
    account: String,
    password: String,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let key = key(&service, &account);
        with_store(&app, &state, |m| {
            m.insert(key, password);
        })?;
        let snapshot = {
            let guard = state.cache.lock().map_err(|e| e.to_string())?;
            guard.as_ref().cloned().unwrap_or_default()
        };
        write_store(&app, &snapshot)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = state;
        let identity = crate::focus::launch_identity(&app.config().identifier);
        let service = native_service(&identity, &service);
        let e = entry(&service, &account)?;
        e.set_password(&password).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub async fn secrets_delete(
    app: AppHandle,
    state: tauri::State<'_, SecretsState>,
    service: String,
    account: String,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let key = key(&service, &account);
        with_store(&app, &state, |m| {
            m.remove(&key);
        })?;
        let snapshot = {
            let guard = state.cache.lock().map_err(|e| e.to_string())?;
            guard.as_ref().cloned().unwrap_or_default()
        };
        write_store(&app, &snapshot)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = state;
        let identity = crate::focus::launch_identity(&app.config().identifier);
        let service = native_service(&identity, &service);
        let e = entry(&service, &account)?;
        match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;
    use tempfile::TempDir;

    #[test]
    fn key_format_is_service_double_colon_account() {
        assert_eq!(key("openai", "alice"), "openai::alice");
        assert_eq!(key("", ""), "::");
    }

    #[test]
    fn read_store_at_missing_path_is_empty() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("nope.json");
        let map = read_store_at(&p).unwrap();
        assert!(map.is_empty());
    }

    #[test]
    fn write_then_read_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("secrets.json");
        let mut m = HashMap::new();
        m.insert(key("svc", "alice"), "p1".into());
        m.insert(key("svc", "bob"), "p2".into());

        write_store_at(&p, &m).unwrap();
        let loaded = read_store_at(&p).unwrap();
        assert_eq!(loaded, m);
    }

    #[test]
    fn write_uses_mode_0600() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("secrets.json");
        write_store_at(&p, &HashMap::new()).unwrap();

        let mode = fs::metadata(&p).unwrap().mode() & 0o777;
        assert_eq!(mode, 0o600, "secrets file must be user-only readable");
    }

    #[test]
    fn write_does_not_leave_tmp_file_on_success() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("secrets.json");
        write_store_at(&p, &HashMap::new()).unwrap();

        let tmp_path = p.with_extension("json.tmp");
        assert!(
            !tmp_path.exists(),
            "tmp file must be renamed away on success"
        );
    }

    #[test]
    fn write_overwrites_existing_atomically() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("secrets.json");

        let mut first = HashMap::new();
        first.insert("a".into(), "1".into());
        write_store_at(&p, &first).unwrap();

        let mut second = HashMap::new();
        second.insert("b".into(), "2".into());
        write_store_at(&p, &second).unwrap();

        let loaded = read_store_at(&p).unwrap();
        assert_eq!(loaded, second);
        assert!(!loaded.contains_key("a"));
    }

    #[test]
    fn read_store_at_garbage_file_errors() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("secrets.json");
        fs::write(&p, b"not json").unwrap();
        assert!(read_store_at(&p).is_err());
    }
}

/// Batch read — single IPC roundtrip for the cold-boot fan-out.
#[tauri::command]
pub async fn secrets_get_all(
    app: AppHandle,
    state: tauri::State<'_, SecretsState>,
    service: String,
    accounts: Vec<String>,
) -> Result<Vec<Option<String>>, String> {
    #[cfg(target_os = "linux")]
    {
        with_store(&app, &state, |m| {
            accounts
                .iter()
                .map(|a| m.get(&key(&service, a)).cloned())
                .collect()
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = state;
        let identity = crate::focus::launch_identity(&app.config().identifier);
        let service = native_service(&identity, &service);
        read_all(&accounts, |a| read_password(&service, a))
    }
}

#[cfg(all(test, not(target_os = "linux")))]
mod keychain_tests {
    use super::*;

    #[test]
    fn native_service_preserves_production_requests() {
        for identity in [
            "app.hylla",
            "app.hylla.dev",
            "app.hylla.test",
            "app.hylla.testing.slot0",
            "other.app",
            "",
        ] {
            for requested in [
                "app.hylla",
                "hylla",
                "terax",
                "terax-ai",
                "custom-service",
                "",
                "app.hylla.test.slot0:terax-ai",
            ] {
                assert_eq!(native_service(identity, requested), requested, "{identity}");
            }
        }
    }

    #[test]
    fn native_service_isolates_every_test_identity_from_production_and_legacy_services() {
        let mut collisions = Vec::new();
        for identity in [
            "app.hylla.test.slot0",
            "app.hylla.test.slot12",
            "app.hylla.test.shared",
            "app.hylla.test.bg-secrets-a1b2-0",
            "app.hylla.test.arbitrary-job",
            "app.hylla.test.",
        ] {
            for requested in [
                "app.hylla",
                "hylla",
                "terax",
                "terax-ai",
                "arbitrary/service:with::delimiters",
                "",
                "秘密",
            ] {
                if native_service(identity, requested) == requested {
                    collisions.push(format!("{identity} -> {requested}"));
                }
            }
        }
        assert!(
            collisions.is_empty(),
            "test identities still select production or legacy services: {collisions:?}"
        );
    }

    #[test]
    fn native_service_routes_exact_terax_ai_request() {
        assert_eq!(
            native_service("app.hylla.test.slot0", "terax-ai"),
            "20:app.hylla.test.slot0:terax-ai"
        );
    }

    #[test]
    fn native_service_keeps_distinct_identity_service_pairs_distinct() {
        let mut selected = std::collections::HashSet::new();
        for identity in [
            "app.hylla.test.slot0",
            "app.hylla.test.slot1",
            "app.hylla.test.shared",
            "app.hylla.test.bg-secrets-a1b2-0",
            "app.hylla.test.",
            "app.hylla.test.秘密",
        ] {
            for requested in ["terax-ai", "custom-service", "", ":", "::", "秘密"] {
                let service = native_service(identity, requested);
                assert_eq!(service, native_service(identity, requested));
                assert!(
                    selected.insert(service),
                    "duplicate route for {identity:?} and {requested:?}"
                );
            }
        }
        assert_eq!(selected.len(), 36);
    }

    #[test]
    fn native_service_prevents_identity_service_delimiter_collisions() {
        for ((left_identity, left_service), (right_identity, right_service)) in [
            (
                ("app.hylla.test.slot0", "extra:terax-ai"),
                ("app.hylla.test.slot0:extra", "terax-ai"),
            ),
            (
                ("app.hylla.test.slot0", ":"),
                ("app.hylla.test.slot0:", ""),
            ),
            (
                ("app.hylla.test.秘密", "extra:terax-ai"),
                ("app.hylla.test.秘密:extra", "terax-ai"),
            ),
        ] {
            assert_eq!(
                format!("{left_identity}:{left_service}"),
                format!("{right_identity}:{right_service}"),
                "control must collide without length framing"
            );
            assert_ne!(
                native_service(left_identity, left_service),
                native_service(right_identity, right_service)
            );
        }
    }

    #[test]
    fn stored_password_reads_no_entry_as_absent() {
        assert_eq!(stored_password(Err(keyring::Error::NoEntry)), Ok(None));
        assert_eq!(stored_password(Ok("k".into())), Ok(Some("k".into())));
    }

    #[test]
    fn stored_password_surfaces_every_other_failure() {
        let failure = keyring::Error::NoStorageAccess("keychain locked".into());
        let err = stored_password(Err(failure)).expect_err("a failure is not absence");
        assert!(err.contains("keychain locked"), "{err}");
    }

    fn accounts(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn read_all_keeps_one_slot_per_account_in_order() {
        let got = read_all(&accounts(&["a", "missing", "c"]), |a| match a {
            "missing" => stored_password(Err(keyring::Error::NoEntry)),
            other => Ok(Some(format!("key-{other}"))),
        });
        assert_eq!(
            got,
            Ok(vec![Some("key-a".into()), None, Some("key-c".into())])
        );
    }

    #[test]
    fn read_all_fails_the_batch_on_one_unreadable_account() {
        let got = read_all(&accounts(&["a", "locked", "c"]), |a| match a {
            "locked" => stored_password(Err(keyring::Error::NoStorageAccess(
                "keychain locked".into(),
            ))),
            other => Ok(Some(format!("key-{other}"))),
        });
        let err = got.expect_err("an unreadable account is not a missing key");
        assert!(err.contains("keychain locked"), "{err}");
    }
}
