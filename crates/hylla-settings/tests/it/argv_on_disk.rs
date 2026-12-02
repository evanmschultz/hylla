//! The on-disk lock for the OTHER side of the secrets boundary: `argv` is the
//! user's own declaration and is persisted VERBATIM, never content-screened.
//!
//! WHY A TEST AND NOT A COMMENT: a content scanner over `argv` is the obvious
//! "helpful" addition, and it would silently discard working declarations — an
//! argv value has no other home to be relocated to, unlike an env value, which
//! belongs in the environment at spawn time. Adding such a scanner reddens this
//! file, and the reader arrives at the ruling instead of at a mystery.
//!
//! WHY FILE-BACKED: an in-memory database writes ZERO bytes, so no in-memory
//! test can assert what reached `settings.db`.
//!
//! NEVER `#[ignore]`: this is a permanent boundary lock, not a probe. Every
//! value here is SYNTHETIC — nothing endorses putting a real credential in
//! `argv`.
//!
//! `tests/it/secret_on_disk.rs` locks the opposite direction.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use camino::Utf8PathBuf;
use hylla_settings::{ApiAuthMode, HarnessProfile, OutputMode, SettingsDb};

/// The four artifacts SQLite may write beside a `settings.db`. Scanned
/// UNCONDITIONALLY — an absent sidecar is `found = false`, never a skip, so a
/// journal-mode change cannot silently shrink the search space.
const ARTIFACTS: [&str; 4] = [
    "settings.db",
    "settings.db-wal",
    "settings.db-shm",
    "settings.db-journal",
];

/// Byte-offset of `needle` in `hay`. Naive whole-buffer scan: a line/UTF-8
/// reader would skip freelist + overflow-page residue.
fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// One artifact's scan verdict; `size = None` means the file does not exist.
struct ArtifactScan {
    name: &'static str,
    sentinel: bool,
    control: bool,
    size: Option<usize>,
}

/// Reads all four artifacts whole and reports sentinel/control presence in each.
fn scan_artifacts(dir: &Path, sentinel: &str, control: &str) -> Vec<ArtifactScan> {
    ARTIFACTS
        .into_iter()
        .map(|name| match std::fs::read(dir.join(name)) {
            Ok(bytes) => ArtifactScan {
                name,
                sentinel: find_bytes(&bytes, sentinel.as_bytes()).is_some(),
                control: find_bytes(&bytes, control.as_bytes()).is_some(),
                size: Some(bytes.len()),
            },
            Err(_) => ArtifactScan {
                name,
                sentinel: false,
                control: false,
                size: None,
            },
        })
        .collect()
}

/// Renders the scan for failure output — a bare `false` tells nobody which file.
fn render(scans: &[ArtifactScan]) -> String {
    scans
        .iter()
        .map(|s| {
            format!(
                "file={} sentinel={} control={} size={}",
                s.name,
                s.sentinel,
                s.control,
                s.size
                    .map_or(-1_i64, |n| i64::try_from(n).unwrap_or(i64::MAX))
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Unique-per-run synthetic sentinel and control. Dep-free uniqueness: `uuid` is
/// not a dependency. Neither string is credential-shaped — the boundary under
/// test is "argv is stored as declared", which needs no secret to demonstrate.
fn sentinel_and_control() -> (String, String) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock >= epoch")
        .as_nanos();
    (
        format!("HYLLA_ARGV_SENTINEL_7f3e-{nanos}"),
        format!("https://argv-ctl-{nanos}.example/v1"),
    )
}

/// THE ORACLE: a synthetic sentinel element in `argv` is accepted, reads back as
/// the IDENTICAL vector, and is present in the raw bytes of `settings.db` or of
/// whichever sidecar SQLite parked it in — the assertion ranges over all four,
/// because pinning one would make a journal-mode change look like a leak fix.
///
/// The positive control is a non-secret `api_base_url` carried on the SAME row:
/// it must be findable by the same byte search, so "sentinel present" cannot be
/// credited to a scan that never ran, and neither can a future "sentinel absent"
/// regression be mistaken for a broken search.
#[tokio::test]
async fn argv_sentinel_round_trips_and_reaches_disk_verbatim() {
    let (sentinel, control) = sentinel_and_control();

    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");

    // The sentinel rides in the DECLARATION SHAPE a secret-shape scanner would
    // target, so the lock catches that class rather than only a bare element.
    // The value itself is transparently synthetic — nothing here is a credential.
    let argv = vec![
        "claude".to_string(),
        "-p".to_string(),
        format!("--api-key={sentinel}"),
        "--flag".to_string(),
    ];
    let profile = HarnessProfile {
        name: "argv-boundary".into(),
        argv: argv.clone(),
        env: BTreeMap::new(),
        env_names: Vec::new(),
        cwd: None,
        config_dir: Utf8PathBuf::from("cfg"),
        mcp_seed: None,
        output_mode: OutputMode::Jsonl,
        timeout_ms: 90_000,
        api_auth_mode: ApiAuthMode::ApiKey,
        api_key_env_var: Some("OPENROUTER_API_KEY".into()),
        api_base_url: Some(control.clone()),
        updated_at: time::OffsetDateTime::UNIX_EPOCH,
    };

    let db = SettingsDb::open(&path).await.expect("open file-backed");
    db.harness_upsert(&profile)
        .await
        .expect("argv is the user's declaration and is not screened");

    let stored = db
        .harness_get("argv-boundary")
        .await
        .expect("read back")
        .expect("row present");
    assert_eq!(
        stored.argv, argv,
        "argv must round-trip element-for-element, each element byte-identical"
    );

    drop(db); // close BEFORE the scan: pending journal state must be settled.

    let scans = scan_artifacts(dir.path(), &sentinel, &control);
    let rendered = render(&scans);
    assert!(
        scans.iter().any(|s| s.control),
        "POSITIVE CONTROL absent — the byte search itself does not work: {rendered}"
    );
    assert!(
        scans.iter().any(|s| s.sentinel),
        "argv element did not reach disk verbatim: {rendered}"
    );
}
