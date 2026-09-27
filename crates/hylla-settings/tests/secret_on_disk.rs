//! D2-α d3.14 — the PERMANENT CI lock for "a resolved env VALUE never reaches
//! `settings.db` bytes", case (A): a FRESH v10 file.
//!
//! Supersedes the d1 `#[ignore]`d RED baseline (commit `b89ebef0`), which
//! asserted the pre-v10 DEFECT and whose "superseded by the v10 GREEN test"
//! note was false until this file existed. Case (B) — the legacy v9 UPGRADE,
//! which is what actually proves ERASURE — lives in-crate at
//! `src/migrate.rs::tests::v9_file_upgrade_erases_env_value_from_disk` because
//! the frozen `DDL_V1..DDL_V9` fixture constants are private.
//!
//! WHY FILE-BACKED: the four v10 tests shipped in `migrate.rs` run on
//! `v9_conn()` = `Builder::new_local(":memory:")`, which writes ZERO bytes — no
//! in-memory test can grep `settings.db`, `-wal`, `-shm`, or `-journal`, so
//! before this file the byte-level claim rested only on a one-shot probe
//! artifact whose probe module was deleted.
//!
//! NEVER `#[ignore]`: this is a permanent gate, not a probe.
//!
//! `SCHEMA_VERSION` is now 11 (D2β), so `SettingsDb::open` lands a v11 file; the
//! guarantee under test is the v10 `DROP COLUMN env` and it must still hold at
//! every later version — the name keeps the v10 reference deliberately.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use camino::Utf8PathBuf;
use hylla_settings::{ApiAuthMode, HarnessProfile, OutputMode, SettingsDb, SettingsError};
use serde_json::json;
use time::OffsetDateTime;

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
/// reader would skip freelist + overflow-page residue, which is exactly where a
/// dropped secret would survive.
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

/// An env value ≥100 KB with `sentinel` embedded MID-value, so it cannot sit in
/// whatever page a scrub happens to touch: 50 000 filler bytes each side push it
/// into overflow pages. A short fixture passes for the wrong reason.
fn overflow_value(sentinel: &str) -> String {
    let filler = "f".repeat(50_000);
    format!("{filler}{sentinel}{filler}")
}

/// Effective `PRAGMA journal_mode`, read on its OWN connection AFTER the grep so
/// the probe cannot create the very sidecars it would be measuring.
async fn journal_mode(path: &Utf8PathBuf) -> String {
    let db = libsql::Builder::new_local(path.as_std_path())
        .build()
        .await
        .expect("probe build");
    let conn = db.connect().expect("probe connect");
    let mut rows = conn.query("PRAGMA journal_mode", ()).await.expect("pragma");
    rows.next()
        .await
        .expect("pragma row")
        .expect("pragma some")
        .get(0)
        .expect("pragma text")
}

/// Unique-per-run sentinel/control pair. Dep-free uniqueness: `uuid` is not a
/// dependency and builders never add deps.
fn sentinel_and_control() -> (String, String) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock >= epoch")
        .as_nanos();
    // Deliberately NOT `OPENROUTER_API_KEY`: that NAME is also written into the
    // `migration.v10.env_dropped` marker, so a name-based control could be
    // satisfied by the marker row alone and would prove nothing about the grep.
    (
        format!("sk-PROBE-{nanos}"),
        format!("https://d2a-ctl-{nanos}.example/v1"),
    )
}

/// The SECOND persisted env-bearing route: `mcp_seed`. The lock previously
/// entered only through `profile.env`, so it shared the blind spot of the check
/// it exists to lock — the seed column is serialized on both write paths, so a
/// value declared in a seed env table lands in `settings.db` bytes on exactly
/// the same terms.
///
/// Same positive control as case (A): a prior env-free, seed-env-free upsert
/// puts a non-secret `api_base_url` on disk, so "sentinel absent" is only
/// believed once the byte search is shown to work.
#[tokio::test]
async fn fresh_v10_refuses_seed_env_value_and_leaves_no_byte_on_disk() {
    let (sentinel, control) = sentinel_and_control();

    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");

    let base = HarnessProfile {
        name: "d25-seed".into(),
        argv: vec!["x".into(), "--flag".into()],
        env: BTreeMap::new(),
        env_names: Vec::new(),
        cwd: None,
        config_dir: Utf8PathBuf::from("cfg"),
        mcp_seed: Some(json!({ "mcpServers": {} })),
        output_mode: OutputMode::Jsonl,
        timeout_ms: 90_000,
        api_auth_mode: ApiAuthMode::ApiKey,
        api_key_env_var: Some("OPENROUTER_API_KEY".into()),
        api_base_url: Some(control.clone()),
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };

    let db = SettingsDb::open(&path).await.expect("open file-backed");
    // Lands the positive control on disk.
    db.harness_upsert(&base)
        .await
        .expect("seed-env-less upsert");

    let mut secret = base.clone();
    secret.mcp_seed = Some(json!({
        "mcpServers": {
            "hylla": {
                "command": "lagom",
                "env": { "OPENROUTER_API_KEY": overflow_value(&sentinel) }
            }
        }
    }));
    let err = db
        .harness_upsert(&secret)
        .await
        .expect_err("seed env values must be refused");
    let SettingsError::EnvValuesNotPersistable { name, names } = &err else {
        panic!("expected EnvValuesNotPersistable, got {err:?}");
    };
    assert_eq!(name, "d25-seed");
    assert_eq!(names, &["OPENROUTER_API_KEY".to_string()]);
    // The error is itself a disclosure surface (logs, MCP results).
    assert!(
        !format!("{err}").contains(&sentinel),
        "value leaked: Display"
    );
    assert!(
        !format!("{err:?}").contains(&sentinel),
        "value leaked: Debug"
    );

    drop(db); // close BEFORE the grep: pending journal state must be settled.

    let scans = scan_artifacts(dir.path(), &sentinel, &control);
    let rendered = render(&scans);
    assert!(
        scans.iter().any(|s| s.control),
        "POSITIVE CONTROL absent — the byte search itself does not work: {rendered}"
    );
    assert!(
        !scans.iter().any(|s| s.sentinel),
        "seed env VALUE reached disk: {rendered}"
    );
}

/// Case (A) — FRESH v10, the write-path lock: a profile carrying a non-empty
/// `env` is refused with typed [`SettingsError::EnvValuesNotPersistable`], the
/// error text names the VARIABLE and never the value, and no byte of the value
/// reaches ANY of the four on-disk artifacts.
///
/// The positive control is a PRIOR SUCCESSFUL upsert of the same profile with an
/// empty `env`: its `api_base_url` is a non-secret salvaged column that MUST be
/// findable, proving the grep works before "sentinel absent" is believed.
#[tokio::test]
async fn fresh_v10_refuses_env_value_and_leaves_no_byte_on_disk() {
    let (sentinel, control) = sentinel_and_control();

    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");

    let base = HarnessProfile {
        name: "d2a-d314".into(),
        argv: vec!["x".into(), "--flag".into()],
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
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };

    let db = SettingsDb::open(&path).await.expect("open file-backed");
    // Lands the positive control on disk.
    db.harness_upsert(&base).await.expect("env-less upsert");

    let mut secret = base.clone();
    secret
        .env
        .insert("OPENROUTER_API_KEY".into(), overflow_value(&sentinel));
    let err = db
        .harness_upsert(&secret)
        .await
        .expect_err("env values must be refused");
    let SettingsError::EnvValuesNotPersistable { name, names } = &err else {
        panic!("expected EnvValuesNotPersistable, got {err:?}");
    };
    assert_eq!(name, "d2a-d314");
    assert_eq!(names, &["OPENROUTER_API_KEY".to_string()]);
    // The error is itself a disclosure surface (logs, MCP results).
    assert!(
        !format!("{err}").contains(&sentinel),
        "value leaked: Display"
    );
    assert!(
        !format!("{err:?}").contains(&sentinel),
        "value leaked: Debug"
    );

    drop(db); // close BEFORE the grep: pending journal state must be settled.

    let scans = scan_artifacts(dir.path(), &sentinel, &control);
    let rendered = render(&scans);
    assert!(
        scans.iter().any(|s| s.control),
        "POSITIVE CONTROL absent — the byte search itself does not work: {rendered}"
    );
    assert!(
        !scans.iter().any(|s| s.sentinel),
        "env VALUE reached disk: {rendered}"
    );

    // Co-located with the grep on purpose: a future switch to WAL would relocate
    // bytes into sidecars, and a stale artifact list would turn "not found" into
    // a vacuous pass. Re-audit the scan set before changing this expectation.
    assert_eq!(
        journal_mode(&path).await,
        "delete",
        "shipped journal mode changed; re-audit ARTIFACTS: {rendered}"
    );
}
