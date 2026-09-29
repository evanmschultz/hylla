//! The app's own stores — preferences, spaces, AI sessions, todos, agents and
//! snippets — kept in settings.db, one row per store holding its whole object.
//!
//! One row per store makes the move from an older build's per-store JSON
//! files a single create-only statement per file: it either lands whole or not
//! at all, and a row that exists is never overwritten, so the move happens once.
//! The old file is left where it was; nothing reads it again.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;

use hylla_settings::SettingsDb;
use serde_json::{Map, Value};
use tauri::{plugin::TauriPlugin, Manager, Runtime, State};
use tokio::sync::Mutex;

/// A store's name and the legacy file an older build kept it in; `forked_file`
/// is read only by [`carry_forked_files`].
pub struct StoreName {
    pub name: &'static str,
    pub forked_file: &'static str,
}

/// The names are `APP_STORES` in `src/lib/appStore.ts`.
pub const STORES: [StoreName; 6] = [
    StoreName {
        name: "settings",
        forked_file: "terax-settings.json",
    },
    StoreName {
        name: "spaces",
        forked_file: "terax-spaces.json",
    },
    StoreName {
        name: "ai-sessions",
        forked_file: "terax-ai-sessions.json",
    },
    StoreName {
        name: "ai-todos",
        forked_file: "terax-ai-todos.json",
    },
    StoreName {
        name: "ai-agents",
        forked_file: "terax-ai-agents.json",
    },
    StoreName {
        name: "ai-snippets",
        forked_file: "terax-ai-snippets.json",
    },
];

pub fn row_key(store: &str) -> String {
    format!("app.store.{store}")
}

fn known(store: &str) -> Result<&'static str, String> {
    STORES
        .iter()
        .map(|s| s.name)
        .find(|n| *n == store)
        .ok_or_else(|| format!("no app store is called {store:?}"))
}

/// Moves each forked store file whose row does not exist yet into settings.db.
/// Returns the files moved. A file that cannot be read or is not a JSON object
/// is an error: starting without it would show settings, spaces and chats that
/// look deleted.
pub async fn carry_forked_files(
    settings: &SettingsDb,
    dir: &Path,
) -> Result<Vec<&'static str>, String> {
    let mut carried = Vec::new();
    for store in &STORES {
        let path = dir.join(store.forked_file);
        // The file is the user's to fix, so the refusal ends with what to do.
        let unusable = |why: String| {
            format!(
                "{} could not be moved into settings.db: {why}. Fix or remove that file, then start Hylla again.",
                path.display()
            )
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(unusable(format!("it could not be read ({e})"))),
        };
        let value: Value =
            serde_json::from_str(&text).map_err(|e| unusable(format!("it is not JSON ({e})")))?;
        if !value.is_object() {
            return Err(unusable("it does not hold an object".to_owned()));
        }
        if settings
            .setting_create(&row_key(store.name), &value)
            .await
            .map_err(|e| format!("store {}: {e}", path.display()))?
        {
            carried.push(store.forked_file);
        }
    }
    Ok(carried)
}

/// Every window shares one copy per store, as `tauri-plugin-store` did, so two
/// windows writing different keys never overwrite each other.
pub struct AppStores {
    settings: SettingsDb,
    loaded: Mutex<HashMap<&'static str, Map<String, Value>>>,
}

impl AppStores {
    pub fn new(settings: SettingsDb) -> Self {
        Self {
            settings,
            loaded: Mutex::new(HashMap::new()),
        }
    }

    /// A missing row is an empty store and writes nothing; a row that is not an
    /// object is an error, never read as empty.
    async fn read_row(&self, store: &'static str) -> Result<Map<String, Value>, String> {
        let row = self
            .settings
            .setting_get(&row_key(store))
            .await
            .map_err(|e| e.to_string())?;
        match row.map(|entry| entry.value) {
            None => Ok(Map::new()),
            Some(Value::Object(map)) => Ok(map),
            Some(_) => Err(format!("{} does not hold an object", row_key(store))),
        }
    }

    pub async fn entries(&self, store: &str) -> Result<Vec<(String, Value)>, String> {
        let store = known(store)?;
        let mut loaded = self.loaded.lock().await;
        if !loaded.contains_key(store) {
            let map = self.read_row(store).await?;
            loaded.insert(store, map);
        }
        Ok(loaded[store]
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect())
    }

    pub async fn get(&self, store: &str, key: &str) -> Result<Option<Value>, String> {
        Ok(self
            .entries(store)
            .await?
            .into_iter()
            .find_map(|(k, v)| (k == key).then_some(v)))
    }

    /// The change is written before the shared copy takes it, so a failed write
    /// leaves every window seeing what is stored.
    async fn change(
        &self,
        store: &str,
        edit: impl FnOnce(&mut Map<String, Value>) -> bool,
    ) -> Result<bool, String> {
        let store = known(store)?;
        let mut loaded = self.loaded.lock().await;
        let mut next = match loaded.get(store) {
            Some(map) => map.clone(),
            None => self.read_row(store).await?,
        };
        let changed = edit(&mut next);
        if changed {
            self.settings
                .setting_set(&row_key(store), &Value::Object(next.clone()))
                .await
                .map_err(|e| e.to_string())?;
        }
        loaded.insert(store, next);
        Ok(changed)
    }

    pub async fn set(&self, store: &str, key: String, value: Value) -> Result<(), String> {
        self.change(store, |map| {
            map.insert(key, value);
            true
        })
        .await
        .map(|_| ())
    }

    pub async fn delete(&self, store: &str, key: &str) -> Result<bool, String> {
        self.change(store, |map| map.remove(key).is_some()).await
    }
}

#[tauri::command]
pub async fn hylla_app_store_entries(
    stores: State<'_, AppStores>,
    store: String,
) -> Result<Vec<(String, Value)>, String> {
    stores.entries(&store).await
}

#[tauri::command]
pub async fn hylla_app_store_get(
    stores: State<'_, AppStores>,
    store: String,
    key: String,
) -> Result<Option<Value>, String> {
    stores.get(&store, &key).await
}

#[tauri::command]
pub async fn hylla_app_store_set(
    stores: State<'_, AppStores>,
    store: String,
    key: String,
    value: Value,
) -> Result<(), String> {
    stores.set(&store, key, value).await
}

#[tauri::command]
pub async fn hylla_app_store_delete(
    stores: State<'_, AppStores>,
    store: String,
    key: String,
) -> Result<bool, String> {
    stores.delete(&store, &key).await
}

/// A plugin, not app setup: plugins initialise before the config windows are
/// built, so no webview can reach a store before its forked file has moved. The
/// commands' state is managed only after the move, so a command that ran first
/// would fail rather than read an empty store. A failure refuses the launch.
pub fn plugin<R: Runtime>(settings: SettingsDb) -> TauriPlugin<R> {
    tauri::plugin::Builder::new("hylla-app-stores")
        .setup(move |app, _api| {
            let dir = app.path().app_data_dir()?;
            let carried = tauri::async_runtime::block_on(carry_forked_files(&settings, &dir))?;
            for file in carried {
                log::info!("moved {file} into settings.db");
            }
            app.manage(AppStores::new(settings.clone()));
            Ok(())
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    async fn db() -> SettingsDb {
        SettingsDb::open_in_memory().await.expect("open settings")
    }

    /// The older build's file for `store`, from the one legacy table.
    fn forked(store: &str) -> &'static str {
        STORES
            .iter()
            .find(|s| s.name == store)
            .map(|s| s.forked_file)
            .expect("a known store")
    }

    async fn row(db: &SettingsDb, store: &str) -> Option<Value> {
        db.setting_get(&row_key(store))
            .await
            .expect("read")
            .map(|e| e.value)
    }

    #[tokio::test]
    async fn a_forked_file_moves_whole_into_its_row_and_stays_on_disk() {
        let dir = TempDir::new().unwrap();
        let saved = json!({"themeId": "nord", "vimMode": true, "customEndpoints": [{"id": "a"}]});
        std::fs::write(dir.path().join(forked("settings")), saved.to_string()).unwrap();
        let db = db().await;

        let carried = carry_forked_files(&db, dir.path()).await.unwrap();

        assert_eq!(carried, vec![forked("settings")]);
        assert_eq!(row(&db, "settings").await, Some(saved));
        assert!(dir.path().join(forked("settings")).exists());
        assert_eq!(row(&db, "spaces").await, None, "no file, no row");
    }

    #[tokio::test]
    async fn the_move_happens_once_and_never_overwrites_a_row() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(forked("spaces")), r#"{"activeId":"old"}"#).unwrap();
        let db = db().await;
        carry_forked_files(&db, dir.path()).await.unwrap();

        let stores = AppStores::new(db.clone());
        stores
            .set("spaces", "activeId".into(), json!("edited since"))
            .await
            .unwrap();

        assert!(carry_forked_files(&db, dir.path())
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            row(&db, "spaces").await,
            Some(json!({"activeId": "edited since"}))
        );
    }

    #[tokio::test]
    async fn an_unreadable_forked_file_refuses_and_writes_nothing() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(forked("ai-todos")), "{ not json").unwrap();
        std::fs::write(dir.path().join(forked("ai-agents")), "[1, 2]").unwrap();
        let db = db().await;

        let err = carry_forked_files(&db, dir.path()).await.unwrap_err();
        assert!(err.contains(forked("ai-todos")), "{err}");
        assert!(
            err.ends_with("Fix or remove that file, then start Hylla again."),
            "{err}"
        );
        assert_eq!(row(&db, "ai-todos").await, None);

        std::fs::remove_file(dir.path().join(forked("ai-todos"))).unwrap();
        let err = carry_forked_files(&db, dir.path()).await.unwrap_err();
        assert!(err.contains("does not hold an object"), "{err}");
        assert_eq!(row(&db, "ai-agents").await, None);
    }

    #[tokio::test]
    async fn reading_an_absent_store_writes_nothing() {
        let db = db().await;
        let stores = AppStores::new(db.clone());
        assert!(stores.entries("ai-snippets").await.unwrap().is_empty());
        assert_eq!(stores.get("ai-snippets", "x").await.unwrap(), None);
        assert!(!stores.delete("ai-snippets", "x").await.unwrap());
        assert_eq!(row(&db, "ai-snippets").await, None);
    }

    #[tokio::test]
    async fn key_writes_merge_into_the_one_stored_object() {
        let db = db().await;
        let stores = AppStores::new(db.clone());
        stores.set("settings", "a".into(), json!(1)).await.unwrap();
        stores
            .set("settings", "b".into(), json!({"x": [1]}))
            .await
            .unwrap();
        assert!(stores.delete("settings", "a").await.unwrap());

        assert_eq!(row(&db, "settings").await, Some(json!({"b": {"x": [1]}})));
        assert_eq!(
            AppStores::new(db).entries("settings").await.unwrap(),
            vec![("b".to_owned(), json!({"x": [1]}))]
        );
    }

    #[tokio::test]
    async fn an_unknown_store_is_refused() {
        let stores = AppStores::new(db().await);
        let err = stores.entries(forked("settings")).await.unwrap_err();
        assert!(err.contains("no app store"), "{err}");
        assert!(stores.set("nope", "k".into(), json!(1)).await.is_err());
    }

    #[tokio::test]
    async fn a_row_that_is_not_an_object_is_an_error_not_an_empty_store() {
        let db = db().await;
        db.setting_set(&row_key("spaces"), &json!([1]))
            .await
            .unwrap();
        let err = AppStores::new(db).entries("spaces").await.unwrap_err();
        assert!(err.contains("does not hold an object"), "{err}");
    }

    /// The FE and this list name the same stores; one added on one side only
    /// would be refused or never moved.
    #[test]
    fn store_names_match_the_frontend_registry() {
        let registry = include_str!("../../src/lib/appStore.ts");
        for store in &STORES {
            assert!(
                registry.contains(&format!("\"{}\"", store.name)),
                "{} is not in APP_STORES",
                store.name
            );
            assert_ne!(store.forked_file, store.name);
        }
    }
}
