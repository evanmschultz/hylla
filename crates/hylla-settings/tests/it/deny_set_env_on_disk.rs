//! The on-disk lock for a deny set's `settings.env`: a declared env VALUE that
//! is not a listed switch set to `"1"` never reaches `settings.db` bytes, and
//! the refusal names the variable and never the value.
//!
//! WHY FILE-BACKED: `SettingsDb::open_in_memory` writes ZERO bytes, so only a
//! file can show a refused value is absent from disk rather than from the API.
//!
//! BOUNDS: the connection arms `PRAGMA secure_delete=ON`, so absence means
//! "never written OR securely erased on this connection"; [`find_bytes`]
//! matches a contiguous run, so a needle split across overflow-page chunks is
//! unfindable. The overflow positive control is what makes absence of an
//! overflow-length needle worth anything.
//!
//! NEVER `#[ignore]`: a permanent boundary lock, not a probe. Every string here
//! is SYNTHETIC and credential-free.
//!
//! Siblings: `secret_on_disk.rs` (harness profile env), `argv_on_disk.rs`,
//! `routes_env_on_disk.rs`.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use camino::Utf8PathBuf;
use hylla_settings::{LagomAsset, SettingsDb, SettingsError};
use serde_json::json;

/// Every artifact SQLite may write beside a `settings.db`, scanned whether or
/// not it exists, so a journal-mode change cannot shrink the search.
const ARTIFACTS: [&str; 4] = [
    "settings.db",
    "settings.db-wal",
    "settings.db-shm",
    "settings.db-journal",
];

/// Wider than any SQLite page, so the control sits in an overflow chain at
/// every page size.
const OVERFLOW_MIN: usize = 65_536;

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Whether `needle` is in any artifact, with a per-file rendering for failures.
fn on_disk(dir: &Path, needle: &str) -> (bool, String) {
    let mut found = false;
    let mut rendered = Vec::new();
    for name in ARTIFACTS {
        match std::fs::read(dir.join(name)) {
            Ok(bytes) => {
                let hit = find_bytes(&bytes, needle.as_bytes()).is_some();
                found |= hit;
                rendered.push(format!("{name}: size={} hit={hit}", bytes.len()));
            }
            Err(_) => rendered.push(format!("{name}: absent")),
        }
    }
    (found, rendered.join(" | "))
}

/// Unique per run and per `tag`, so one needle can never be credited for
/// another and no unrelated byte run can spell it.
fn sentinel(tag: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock >= epoch")
        .as_nanos();
    format!("sk-SYNTHETIC-{tag}-{nanos}")
}

/// `needle` MID-value with 50 000 filler bytes each side, so it lands in
/// overflow pages rather than a cell a scrub happens to touch.
fn overflow(needle: &str) -> String {
    let filler = "f".repeat(50_000);
    format!("{filler}{needle}{filler}")
}

fn journal_mode(path: &Utf8PathBuf) -> String {
    rusqlite::Connection::open(path.as_std_path())
        .expect("probe open")
        .query_row("PRAGMA journal_mode", (), |row| row.get(0))
        .expect("pragma text")
}

/// THE ORACLE: each refused `settings.env` value reaches no byte of any
/// artifact and no byte of the error, the error names the variable, and the
/// same search finds an accepted overflow-length entry written through the
/// same door.
#[tokio::test]
async fn refused_deny_set_env_values_reach_no_byte_while_an_accepted_entry_does() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
    let db = SettingsDb::open(&path).await.expect("open file-backed");

    let unlisted = sentinel("UNLISTED");
    let listed_off_value = sentinel("LISTEDVALUE");
    let not_an_object = sentinel("NOTOBJECT");
    let shadowed = sentinel("SHADOWED");
    let cases = [
        (
            "ANTHROPIC_API_KEY",
            json!({"deny": [], "settings": {"env": {"ANTHROPIC_API_KEY": overflow(&unlisted)}}})
                .to_string(),
            &unlisted,
        ),
        (
            "CLAUDE_CODE_DISABLE_CRON",
            json!({"deny": [], "settings": {"env": {"CLAUDE_CODE_DISABLE_CRON": overflow(&listed_off_value)}}})
                .to_string(),
            &listed_off_value,
        ),
        (
            "settings.env",
            json!({"deny": [], "settings": {"env": overflow(&not_an_object)}}).to_string(),
            &not_an_object,
        ),
        // A value hidden behind a repeat of its own key: a parsed object keeps only the last,
        // listed, value, so without the repeat refusal this would pass the env check.
        (
            "/settings/env/CLAUDE_CODE_DISABLE_CRON",
            format!(
                r#"{{"deny":[],"settings":{{"env":{{"CLAUDE_CODE_DISABLE_CRON":"{}","CLAUDE_CODE_DISABLE_CRON":"1"}}}}}}"#,
                overflow(&shadowed)
            ),
            &shadowed,
        ),
    ];
    for (named, document, needle) in &cases {
        let err = db
            .deny_set_set("leaky", document)
            .await
            .expect_err("a declared env value must be refused");
        assert!(
            matches!(
                err,
                SettingsError::InvalidLagomAsset {
                    kind: LagomAsset::DenySet,
                    ..
                }
            ),
            "{named}: {err:?}"
        );
        let rendered = format!("{err} {err:?}");
        assert!(rendered.contains(named), "{named}: refusal omits it: {err}");
        assert!(
            !rendered.contains(needle.as_str()),
            "{named}: the value leaked into the error"
        );
    }
    assert!(
        db.setting_get(&LagomAsset::DenySet.key("leaky"))
            .await
            .expect("get")
            .is_none(),
        "a refused deny set wrote a row"
    );
    // Scanned open and closed: in WAL the `-wal` and `-shm` sidecars hold the
    // newest pages only until the last connection closes, checkpoints them
    // into the main file and removes them.
    let refused_absent = |when: &str| {
        for (named, _, needle) in &cases {
            let (found, rendered) = on_disk(dir.path(), needle);
            assert!(
                !found,
                "{when}: {named}: refused env value reached disk: {rendered}"
            );
        }
    };
    refused_absent("open, WAL sidecars live");
    drop(db);
    refused_absent("closed, checkpointed");

    // Positive control through the SAME door: `deny` is stored verbatim, so an
    // overflow-length entry of the test's choosing must be findable.
    let control = sentinel("CONTROL");
    let control_entry = overflow(&control);
    assert!(control_entry.len() >= OVERFLOW_MIN);
    let db = SettingsDb::open(&path).await.expect("reopen");
    db.deny_set_set(
        "control",
        &json!({"deny": [control_entry], "settings": {"env": {"CLAUDE_CODE_DISABLE_CRON": "1"}}})
            .to_string(),
    )
    .await
    .expect("a listed switch set to \"1\" is accepted");
    drop(db);
    let (found, rendered) = on_disk(dir.path(), &control);
    assert!(
        found,
        "POSITIVE CONTROL absent — the byte search does not work: {rendered}"
    );
    for (named, _, needle) in &cases {
        let (found, rendered) = on_disk(dir.path(), needle);
        assert!(!found, "{named}: surfaced after a later write: {rendered}");
    }

    // WAL puts bytes in the `-wal` and `-shm` sidecars ARTIFACTS scans; another
    // mode's sidecars would turn "not found" into a vacuous pass.
    assert_eq!(
        journal_mode(&path),
        "wal",
        "shipped journal mode changed; re-audit ARTIFACTS"
    );
}
