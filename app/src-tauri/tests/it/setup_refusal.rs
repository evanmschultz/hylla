//! One bad setting must not hold the whole desktop app hostage. A phone-link
//! row that cannot be read is read inside Tauri setup, where a refusal would
//! exit the app; only the running process shows that it did not.
//!
//! The config windows are `visible: false` and only the frontend shows them,
//! which a test build pointed at an absent dev server never loads. The app
//! still runs its event loop, which activates it, so it starts in the
//! background (`background::launch`). The pre-build `none` path is locked by
//! `desktop_settings_refusal.rs`.

use crate::background;

use std::path::Path;
use std::time::{Duration, Instant};

// Tracked by slow-two-real-app-launch-tests-take-over-30-s-alone-and-time-out-at-90-s-in-a-gate-round-2026-11-22.
#[test]
#[ignore = "turn back on and fix once the test app starts fast; card slow-two-real-app-launch-tests-take-over-30-s-alone-and-time-out-at-90-s-in-a-gate-round-2026-11-22"]
fn an_unreadable_phone_link_row_launches_with_the_link_off_and_the_row_named() {
    let data_root = tempfile::tempdir().expect("a temp data root");
    let record = tempfile::tempdir().expect("a temp record dir");
    let record_file = record.path().join("dialog.txt");

    let settings_db = camino::Utf8PathBuf::from_path_buf(data_root.path().join("settings.db"))
        .expect("a utf-8 temp dir");
    tauri::async_runtime::block_on(async {
        let db = hylla_settings::SettingsDb::open(&settings_db)
            .await
            .expect("settings.db opens");
        // Missing every bound: a row no save could have written.
        db.setting_set(
            hylla_settings::PHONE_LINK_KEY,
            &serde_json::json!({ "enabled": true }),
        )
        .await
        .expect("the raw row is written");
    });
    // This binary carries the installed app's identifier, and plugin and app
    // setup read the app data dir and rewrite agent hooks under HOME: pointed at
    // the real HOME they would read the installed app's stores and edit the
    // user's agent configs.
    let home = tempfile::tempdir().expect("a temp home");
    let app_data = app_data_under(home.path());
    if let Some(dir) = &app_data {
        std::fs::create_dir_all(dir).expect("a temp app data dir");
        std::fs::write(dir.join(LEGACY_SETTINGS_FILE), SAVED).expect("a forked store");
    }

    let log = record.path().join("app.log");
    let path = |p: &Path| p.to_str().expect("a utf-8 temp dir").to_owned();
    let mut app = background::launch(
        Path::new(env!("CARGO_BIN_EXE_hylla-app")),
        &[
            ("HOME", path(home.path())),
            ("HYLLA_DATA_DIR", path(data_root.path())),
            ("HYLLA_DESKTOP__REFUSAL_DIALOG", "record".to_owned()),
            ("HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD", path(&record_file)),
        ],
        Some(&log),
    );

    let names_row = |line: &str| {
        line.contains("remote terminal:")
            && line.contains(&format!("`{}`", hylla_settings::PHONE_LINK_KEY))
            && line.contains("Settings > Pairing")
    };
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut named = None;
    while named.is_none() && Instant::now() < deadline {
        named = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .find(|line| names_row(line))
            .map(str::to_owned);
        if !app.alive() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // The line lands in setup; a launch that is going to refuse has exited by
    // the time the app would have settled.
    std::thread::sleep(Duration::from_secs(2));
    let running = app.alive();
    drop(app);
    let logged = std::fs::read_to_string(&log).unwrap_or_default();
    let refused = data_root.path().join("startup-refusal.txt").exists();
    let shown = std::fs::read_to_string(&record_file).unwrap_or_default();

    assert_eq!(
        (named.is_some(), running, refused, shown.as_str()),
        (true, true, false, ""),
        "stdout and stderr: {logged}"
    );
    // The forked store moved from the temp HOME proves the launch read there,
    // and so never the real one. Every saved field must arrive as saved; a
    // build that loads the front end adds its own fields to the row, so the
    // row is checked to carry the saved ones, not to be nothing else.
    if app_data.is_some() {
        let moved = tauri::async_runtime::block_on(async {
            hylla_settings::SettingsDb::open(&settings_db)
                .await
                .expect("settings.db reopens")
                .setting_get("app.store.settings")
                .await
                .expect("the row reads")
                .map(|entry| entry.value)
        });
        let saved: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(SAVED).expect("json");
        let row = moved.unwrap_or_else(|| panic!("no moved row; stdout and stderr: {logged}"));
        let carried: serde_json::Map<String, serde_json::Value> = saved
            .keys()
            .filter_map(|key| Some((key.clone(), row.get(key)?.clone())))
            .collect();
        assert_eq!(carried, saved, "row {row}; stdout and stderr: {logged}");
    }
}

const SAVED: &str = r#"{"themeId":"saved-before-the-rename"}"#;
/// Legacy: the settings file an older build kept, which startup carries forward.
const LEGACY_SETTINGS_FILE: &str = "terax-settings.json";

/// Where Tauri resolves `app.hylla`'s data dir for a given HOME. Windows ignores
/// HOME, so there is nothing to redirect or check.
fn app_data_under(home: &std::path::Path) -> Option<std::path::PathBuf> {
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(target_os = "linux") {
        home.join(".local/share")
    } else {
        return None;
    };
    Some(base.join("app.hylla"))
}
