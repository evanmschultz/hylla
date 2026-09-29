//! What the real binary carries forward from an older build when it starts:
//! agent hooks in the user's agent configs, and the legacy store files. Only
//! the running process shows the startup path calls them.
//!
//! Unix only: the binary finds HOME through `dirs`, which reads `$HOME` there
//! and the Windows known-folder API, which no variable redirects. On Windows
//! these launches would read and edit the real user's files.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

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

    fn spawn(&self) -> Child {
        Command::new(env!("CARGO_BIN_EXE_hylla-app"))
            .env("HOME", self.home.path())
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("RUST_LOG")
            .env("HYLLA_DATA_DIR", self.data_root.path())
            .env("HYLLA_DESKTOP__REFUSAL_DIALOG", "record")
            .env("HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD", &self.record_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the built binary spawns")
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

/// Polls until `done` holds or the child exits; returns whether it held. A
/// launch that never calls the migration waits out the deadline and fails.
fn wait_for(child: &mut Child, done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        if child.try_wait().expect("the child is waitable").is_some() {
            return done();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    done()
}

fn stop(mut child: Child) {
    // Tidy-up of a child the assertions are already about.
    let _ = child.kill();
    let _ = child.wait();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[test]
fn a_forked_agent_hook_is_rewritten_when_the_app_starts() {
    let launch = Launch::new();
    let claude = launch.plant(".claude/settings.json", FORKED_CLAUDE);
    let codex = launch.plant(".codex/hooks.json", FORKED_CODEX);

    let mut child = launch.spawn();
    let rewritten = || {
        !read(&claude).contains(LEGACY_MARKER_NAME)
            && !read(&codex).contains(LEGACY_MARKER_NAME)
            && read(&claude).contains("notify;Hylla;finished")
            && read(&codex).contains("notify;Hylla;codex;finished")
    };
    let seen = wait_for(&mut child, rewritten);
    stop(child);

    let claude_text = read(&claude);
    let codex_text = read(&codex);
    assert!(seen, "claude: {claude_text}\ncodex: {codex_text}");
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

#[test]
fn an_unreadable_forked_store_refuses_the_launch_and_says_what_to_do() {
    let launch = Launch::new();
    let app_data = app_data_under(launch.home.path());
    std::fs::create_dir_all(&app_data).expect("a temp app data dir");
    let forked = app_data.join(LEGACY_SETTINGS_FILE);
    std::fs::write(&forked, "{ not json").expect("a forked store");

    let mut child = launch.spawn();
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut status = None;
    while status.is_none() && Instant::now() < deadline {
        status = child.try_wait().expect("the child is waitable");
        std::thread::sleep(Duration::from_millis(100));
    }
    stop(child);

    let refusal = read(&launch.data_root.path().join("startup-refusal.txt"));
    let shown = read(&launch.record_file);
    assert_eq!(
        status.map(|s| s.code()),
        Some(Some(1)),
        "refusal: {refusal}\ndialog: {shown}"
    );
    for text in [&refusal, &shown] {
        assert!(text.contains(LEGACY_SETTINGS_FILE), "{text}");
        assert!(
            text.contains("Fix or remove that file, then start Hylla again."),
            "{text}"
        );
    }
    assert_eq!(read(&forked), "{ not json", "the file is left as it was");
}
