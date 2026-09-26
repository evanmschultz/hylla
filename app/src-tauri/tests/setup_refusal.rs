//! One bad setting must not hold the whole desktop app hostage. A phone-link
//! row that cannot be read is read inside Tauri setup, where a refusal would
//! exit the app; only the running process shows that it did not.
//!
//! The config windows are `visible: false` and only the frontend shows them,
//! which a test build pointed at an absent dev server never loads, so the
//! spawn opens nothing on the machine running it. The pre-build `none` path
//! is locked by `desktop_settings_refusal.rs`.

use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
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

    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla-app"))
        .env_remove("RUST_LOG")
        .env("HYLLA_DATA_DIR", data_root.path())
        .env("HYLLA_DESKTOP__REFUSAL_DIALOG", "record")
        .env("HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD", &record_file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the built binary spawns");

    let (lines, seen) = mpsc::channel();
    let stdout = child.stdout.take().expect("stdout is piped");
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let stderr = std::thread::spawn(move || {
        let mut text = String::new();
        // Diagnostics only: a read error leaves what was read.
        let _ = stderr.read_to_string(&mut text);
        text
    });

    let names_row = |line: &str| {
        line.contains("remote terminal:")
            && line.contains(&format!("`{}`", hylla_settings::PHONE_LINK_KEY))
            && line.contains("Settings > Phone link")
    };
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut logged = Vec::new();
    let mut named = None;
    while named.is_none() && Instant::now() < deadline {
        match seen.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                if names_row(&line) {
                    named = Some(line.clone());
                }
                logged.push(line);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if child.try_wait().expect("the child is waitable").is_some() {
            break;
        }
    }
    // The line lands in setup; a launch that is going to refuse has exited by
    // the time the app would have settled.
    std::thread::sleep(Duration::from_secs(2));
    let status = child.try_wait().expect("the child is waitable");
    // Tidy-up of a child the assertion is already about.
    let _ = child.kill();
    let _ = child.wait();
    let stderr = stderr.join().unwrap_or_default();
    let refused = data_root.path().join("startup-refusal.txt").exists();
    let shown = std::fs::read_to_string(&record_file).unwrap_or_default();

    assert_eq!(
        (named.is_some(), status, refused, shown.as_str()),
        (true, None, false, ""),
        "stdout: {logged:#?}\nstderr: {stderr}"
    );
}
