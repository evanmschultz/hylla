//! What the real binary carries forward from an older build when it starts:
//! agent hooks in the user's agent configs, and the legacy store files. Only
//! the running process shows the startup path calls them.
//!
//! Also, that a launch naming no HOME gets one of its own.
//!
//! Unix only: the binary finds HOME through `dirs`, which reads `$HOME` there
//! and the Windows known-folder API, which no variable redirects. On Windows
//! these launches would read and edit the real user's files.
//!
//! The app runs its event loop here, so it starts in the background
//! (`background::launch`), never exec'd from the test.
#![cfg(unix)]

use crate::background;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use background::Reaped;

/// Legacy names an older build wrote; this file's only reason to hold them is
/// to prove they are carried forward.
const LEGACY_MARKER_NAME: &str = "Terax";
const LEGACY_TERMINAL_ENV: &str = "TERAX_TERMINAL";
const LEGACY_SETTINGS_FILE: &str = "terax-settings.json";

/// Exactly what an older build installed for Claude and Codex, beside a
/// hook and a setting the user wrote.
const FORKED_CLAUDE: &str = r#"{
  "permissions": { "allow": ["Bash"] },
  "hooks": { "Stop": [
    { "hooks": [ { "type": "command", "command": "say done" } ] },
    { "hooks": [ { "type": "command", "command": "[ -n \"$TERAX_TERMINAL\" ] && printf '{\"terminalSequence\":\"\\\\u001b]777;notify;Terax;finished\\\\u0007\"}' || true" } ] }
  ] }
}"#;
const FORKED_CODEX: &str = r#"{
  "hooks": { "Stop": [
    { "hooks": [ { "type": "command", "command": "[ -n \"$TERAX_TERMINAL\" ] && printf '\\033]777;notify;Terax;codex;finished\\007' > /dev/tty; printf '{}'" } ] }
  ] }
}"#;

struct Launch {
    home: tempfile::TempDir,
    data_root: tempfile::TempDir,
    record_file: PathBuf,
    _record: tempfile::TempDir,
}

impl Launch {
    fn new() -> Self {
        let record = tempfile::tempdir().expect("a temp record dir");
        Self {
            home: tempfile::tempdir().expect("a temp home"),
            data_root: tempfile::tempdir().expect("a temp data root"),
            record_file: record.path().join("dialog.txt"),
            _record: record,
        }
    }

    fn plant(&self, relative: &str, contents: &str) -> PathBuf {
        let path = self.home.path().join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a temp dir");
        std::fs::write(&path, contents).expect("a planted file");
        path
    }

    fn spawn(&self) -> Reaped {
        let path = |p: &Path| p.to_str().expect("a utf-8 temp dir").to_owned();
        background::launch(
            Path::new(env!("CARGO_BIN_EXE_hylla-app")),
            &[
                ("HOME", path(self.home.path())),
                ("HYLLA_DATA_DIR", path(self.data_root.path())),
                ("HYLLA_DESKTOP__REFUSAL_DIALOG", "record".to_owned()),
                (
                    "HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD",
                    path(&self.record_file),
                ),
            ],
            None,
        )
    }
}

/// Where Tauri resolves `app.hylla`'s data dir for a given HOME.
fn app_data_under(home: &Path) -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        home.join(".local/share")
    };
    base.join("app.hylla")
}

/// Polls until `done` holds or the app exits; returns whether it held. A
/// launch that never calls the migration waits out the deadline and fails.
fn wait_for(app: &mut Reaped, done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        if !app.alive() {
            return done();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    done()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[test]
fn a_forked_agent_hook_is_rewritten_when_the_app_starts() {
    let launch = Launch::new();
    let claude = launch.plant(".claude/settings.json", FORKED_CLAUDE);
    let codex = launch.plant(".codex/hooks.json", FORKED_CODEX);

    let mut app = launch.spawn();
    let rewritten = || {
        !read(&claude).contains(LEGACY_MARKER_NAME)
            && !read(&codex).contains(LEGACY_MARKER_NAME)
            && read(&claude).contains("notify;Hylla;finished")
            && read(&codex).contains("notify;Hylla;codex;finished")
    };
    let seen = wait_for(&mut app, rewritten);
    // An app that ends before its setup reaches the migration says why only
    // in its own output.
    let alive = app.alive();
    let output = app.output();
    drop(app);

    let claude_text = read(&claude);
    let codex_text = read(&codex);
    assert!(
        seen,
        "alive: {alive}\nclaude: {claude_text}\ncodex: {codex_text}\noutput:\n{output}"
    );
    for text in [&claude_text, &codex_text] {
        assert!(!text.contains(LEGACY_TERMINAL_ENV), "{text}");
        assert!(text.contains("HYLLA_TERMINAL"), "{text}");
    }
    let claude: serde_json::Value = serde_json::from_str(&claude_text).expect("json");
    assert_eq!(claude["permissions"]["allow"][0], "Bash");
    assert_eq!(
        claude["hooks"]["Stop"][0]["hooks"][0]["command"],
        "say done"
    );
    // Only the event the user had on is rewritten.
    assert_eq!(
        claude["hooks"].as_object().expect("hooks").len(),
        1,
        "{claude_text}"
    );
}

/// Files under `dir`, at any depth.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    read.flatten()
        .flat_map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => files_under(&e.path()),
            Ok(t) if t.is_file() => vec![e.path()],
            _ => Vec::new(),
        })
        .collect()
}

/// A launch that names no HOME still never gets the developer's: the app
/// writes its first files (its log) into a home the launch made, and that
/// home goes with the launch.
#[test]
fn a_launch_without_a_home_gets_one_of_its_own() {
    let launch = Launch::new();
    let path = |p: &Path| p.to_str().expect("a utf-8 temp dir").to_owned();
    let mut app = background::launch(
        Path::new(env!("CARGO_BIN_EXE_hylla-app")),
        &[
            ("HYLLA_DATA_DIR", path(launch.data_root.path())),
            ("HYLLA_DESKTOP__REFUSAL_DIALOG", "record".to_owned()),
            (
                "HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD",
                path(&launch.record_file),
            ),
        ],
        None,
    );
    let home = app.home().to_path_buf();
    assert_ne!(
        Some(&home),
        std::env::var_os("HOME").map(PathBuf::from).as_ref(),
        "the launch kept this process's HOME"
    );
    let wrote = wait_for(&mut app, || !files_under(&home).is_empty());
    // The web view's store follows CFFIXED_USER_HOME, and is made a moment
    // after the app's first write.
    let webkit = app
        .bundle_id()
        .map(|id| home.join("Library/WebKit").join(id));
    let webkit_here = webkit
        .as_ref()
        .map(|dir| wait_for(&mut app, || !files_under(dir).is_empty()));
    app.stop();
    let written = files_under(&home);
    drop(app);
    eprintln!("the app wrote, in its own home: {written:#?}");
    assert!(wrote, "the app wrote nothing under {}", home.display());
    assert!(!home.exists(), "{} outlived the launch", home.display());
    if let (Some(dir), Some(here)) = (webkit, webkit_here) {
        assert!(here, "WebKit wrote nothing in {}", dir.display());
    }
}

/// An older build's settings file holding only comments declares nothing, so
/// the app starts, and says once in its log that the file may go. Logged from
/// before the log plugin exists, the line is lost.
#[test]
fn a_comments_only_retired_settings_file_starts_and_is_logged_once() {
    let launch = Launch::new();
    std::fs::write(
        launch.data_root.path().join("desktop-settings.toml"),
        "# Hylla desktop settings\n\n# nothing set\n",
    )
    .expect("a retired file");
    let line = "holds only comments; nothing reads it, and it may be deleted";

    let mut app = launch.spawn();
    let deadline = Instant::now() + Duration::from_secs(90);
    while !app.output().contains(line) && app.alive() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    let seen = app.output().contains(line);
    let alive = app.alive();
    let output = app.output();
    drop(app);

    assert!(seen && alive, "alive: {alive}\noutput:\n{output}");
    assert_eq!(output.matches(line).count(), 1, "{output}");
}

#[test]
fn an_unreadable_forked_store_refuses_the_launch_and_says_what_to_do() {
    let launch = Launch::new();
    let app_data = app_data_under(launch.home.path());
    std::fs::create_dir_all(&app_data).expect("a temp app data dir");
    let forked = app_data.join(LEGACY_SETTINGS_FILE);
    std::fs::write(&forked, "{ not json").expect("a forked store");

    let mut app = launch.spawn();
    let deadline = Instant::now() + Duration::from_secs(90);
    while app.alive() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    let exited = !app.alive();
    // A background launch is launchd's child, so its exit code is not
    // observable here: on macOS the verdict is that it ended ON ITS OWN and
    // left the refusal in both places. Where it is this test's child, the
    // code is asserted as well.
    let code = app.exit_code();
    drop(app);

    let refusal = read(&launch.data_root.path().join("startup-refusal.txt"));
    let shown = read(&launch.record_file);
    assert!(
        exited,
        "the refused launch was still running after 90s\nrefusal: {refusal}\ndialog: {shown}"
    );
    if let Some(code) = code {
        assert_eq!(code, Some(1), "refusal: {refusal}\ndialog: {shown}");
    }
    for text in [&refusal, &shown] {
        assert!(text.contains(LEGACY_SETTINGS_FILE), "{text}");
        assert!(
            text.contains("Fix or remove that file, then start Hylla again."),
            "{text}"
        );
    }
    assert_eq!(read(&forked), "{ not json", "the file is left as it was");
}

/// The command a refused launch names moves the old file's settings into
/// settings.db, and the next launch starts and runs. The command runs through
/// the `hylla` CLI this app carries, in this process: a suite that launches the
/// app in the background never execs anything itself.
// Tracked by slow-two-real-app-launch-tests-take-over-30-s-alone-and-time-out-at-90-s-in-a-gate-round-2026-11-22.
#[test]
#[ignore = "turn back on and fix once the test app starts fast; card slow-two-real-app-launch-tests-take-over-30-s-alone-and-time-out-at-90-s-in-a-gate-round-2026-11-22"]
fn the_import_a_refused_launch_names_clears_it_and_the_app_starts() {
    let launch = Launch::new();
    let file = launch.data_root.path().join("desktop-settings.toml");
    std::fs::write(&file, RETIRED_TEXT).expect("a retired file that declares values");

    let mut app = launch.spawn();
    let deadline = Instant::now() + Duration::from_secs(90);
    while app.alive() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    let exited = !app.alive();
    drop(app);
    let refusal = read(&launch.data_root.path().join("desktop-settings-refusal.txt"));
    assert!(exited, "the launch over the file did not stop: {refusal}");
    let command = refusal
        .lines()
        .map(str::trim)
        .find(|line| line.contains("hylla settings import-toml"))
        .unwrap_or_else(|| panic!("the refusal names no import command:\n{refusal}"))
        .to_owned();

    // `HYLLA_DATA_DIR='<root>' hylla settings import-toml '<file>'`: the two
    // quoted words, each one shell word as the refusal writes it.
    let words: Vec<&str> = command.split('\'').skip(1).step_by(2).collect();
    let [root, named] = words[..] else {
        panic!("the command is not HYLLA_DATA_DIR='<root>' hylla settings import-toml '<file>': {command}");
    };
    assert!(
        command.starts_with("HYLLA_DATA_DIR='")
            && command.contains("' hylla settings import-toml '"),
        "{command}"
    );
    let cli = hylla_cli::cmd::Cli {
        json: false,
        config: None,
        command: hylla_cli::cmd::Commands::Settings(hylla_cli::cmd::settings::SettingsArgs {
            action: hylla_cli::cmd::settings::SettingsAction::ImportToml { file: named.into() },
        }),
    };
    let env = hylla_cli::cmd::common::HostEnv::with_data_dir(camino::Utf8Path::new(root));
    let report = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime")
        .block_on(hylla_cli::cmd::run_in(cli, &env))
        .unwrap_or_else(|e| panic!("{command}: {e:#}"))
        .expect("import-toml reports");
    let hylla_cli::report::Report::Settings(hylla_cli::cmd::settings::SettingsReport::Imported {
        rows,
        already_in_phone_link,
        ..
    }) = &report
    else {
        panic!("not an import: {report:?}");
    };
    let moved: Vec<(&str, &[String])> = rows
        .iter()
        .map(|row| (row.row.as_str(), row.keys.as_slice()))
        .collect();
    assert_eq!(
        moved,
        [
            ("explorer", &["explorer.protected_paths".to_owned()][..]),
            ("ingest.split", &["ingest.split.max_chars".to_owned()][..]),
        ],
        "{report:?}"
    );
    assert_eq!(
        (
            already_in_phone_link.as_slice(),
            hylla_settings::shipped_phone_link()
                .expect("the seed parses")
                .tuning
                .typing_hold_ms
        ),
        (&["remote_terminal.typing_hold_ms".to_owned()][..], 400),
        "{report:?}"
    );
    assert!(!file.exists(), "the old file is still in place");
    assert_eq!(
        read(
            &launch
                .data_root
                .path()
                .join("desktop-settings.toml.imported")
        ),
        RETIRED_TEXT,
        "the old file was kept, renamed, as it was"
    );

    // The first launch's refusal is in the record; only a second one may be.
    std::fs::remove_file(&launch.record_file).expect("clear the first refusal's record");
    let mut app = launch.spawn();
    let deadline = Instant::now() + Duration::from_secs(90);
    while !app.output().contains("focus: ") && app.alive() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    let started = app.output().contains("focus: ");
    let alive = app.alive();
    let output = app.output();
    drop(app);
    assert!(started && alive, "alive: {alive}\noutput:\n{output}");
    assert_eq!(read(&launch.record_file), "", "a refusal was shown");
}

/// An older build's settings file that declares two values, and one phone
/// link value equal to the shipped link's.
const RETIRED_TEXT: &str = "# mine\n[explorer]\nprotected_paths = [\"~/Kept\"]\n[ingest.split]\n\
     max_chars = 3000\n[remote_terminal]\ntyping_hold_ms = 400\n";
