//! D2-α d1 — RED BASELINE probe: proves a resolved API-key VALUE lands on disk
//! in plaintext at pre-v10 `SCHEMA_VERSION` (`harness.rs:140` serializes the
//! whole `env` map into the `env` column).
//!
//! WHY IT ASSERTS **PRESENCE**: this is the measurement the v10 fix is scored
//! against. A probe that merely reports would go vacuously green if it were
//! broken (wrong file, handle not closed, sentinel never written), and the
//! later "secret is GONE" test would then be measured against nothing. Asserting
//! the defect makes the probe FAIL CLOSED.
//!
//! WHY FILE-BACKED: `SettingsDb::open_in_memory` (`lib.rs:115`) writes zero
//! bytes — grepping it proves nothing.
//!
//! WHY A UNIQUE CONTROL: bare `OPENROUTER_API_KEY` also appears in the shipped
//! omp default profile (`harness.rs:403`), so a bare positive control can be
//! satisfied by the wrong row or the wrong file.
//!
//! One-shot, `#[ignore]`d: superseded by the v10 GREEN test.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use camino::Utf8PathBuf;
use hylla_settings::{ApiAuthMode, HarnessProfile, OutputMode, SettingsDb};
use time::OffsetDateTime;

/// Byte-offset of `needle` in `hay`, or `None`. Naive scan — fixture-sized
/// inputs, and a whole-file search must reach freelist/overflow residue that a
/// line reader would skip.
fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[ignore = "one-shot pre-v10 RED baseline; ASSERTS THE DEFECT"]
#[tokio::test]
async fn secret_on_disk_red_baseline_finds_plaintext_api_key_value() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock >= epoch")
        .as_nanos();
    // Dep-free uniqueness: `uuid` is not a dev-dep and builders never add deps.
    let sentinel = format!("sk-PROBE-{nanos}");
    let control = format!("OPENROUTER_API_KEY__D2A_{nanos}");

    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");

    let mut env = BTreeMap::new();
    env.insert(control.clone(), sentinel.clone());
    let profile = HarnessProfile {
        prefix: "d2a-probe".into(),
        cmd: "x".into(),
        headless_cmd: "x -q".into(),
        args: vec!["--flag".into()],
        env,
        cwd: None,
        config_dir: Utf8PathBuf::from("cfg"),
        mcp_seed: None,
        output_mode: OutputMode::Jsonl,
        timeout_ms: 90_000,
        api_auth_mode: ApiAuthMode::ApiKey,
        api_key_env_var: Some(control.clone()),
        api_base_url: Some("https://example.test/v1".into()),
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };

    let db = SettingsDb::open(&path).await.expect("open file-backed");
    db.harness_upsert(&profile).await.expect("upsert");
    drop(db); // close BEFORE grep: pending WAL/journal state must be settled.

    // Whole-file reads of every artifact SQLite may have written.
    let names = [
        "settings.db",
        "settings.db-wal",
        "settings.db-shm",
        "settings.db-journal",
    ];
    let mut facts = Vec::new();
    let mut sentinel_hit = false;
    let mut control_hit = false;
    for name in names {
        let p = dir.path().join(name);
        let (found, offset, size) = match std::fs::read(&p) {
            Ok(bytes) => {
                let off = find_bytes(&bytes, sentinel.as_bytes());
                if off.is_some() {
                    sentinel_hit = true;
                }
                if find_bytes(&bytes, control.as_bytes()).is_some() {
                    control_hit = true;
                }
                (
                    off.is_some(),
                    off.map_or(-1, |o| o as i64),
                    bytes.len() as i64,
                )
            }
            // Absent sidecar = a FACT of the journal mode, reported as size=-1.
            Err(_) => (false, -1, -1),
        };
        facts.push(format!(
            "file={name} found={found} offset={offset} size={size}"
        ));
    }

    // Own connection, opened AFTER the grep so it cannot create sidecars that
    // perturb the artifacts just measured (`SettingsDb::conn` is pub(crate),
    // `lib.rs:123`).
    let probe = libsql::Builder::new_local(path.as_std_path())
        .build()
        .await
        .expect("probe build");
    let conn = probe.connect().expect("probe connect");
    let mut rows = conn.query("PRAGMA journal_mode", ()).await.expect("pragma");
    let journal_mode: String = rows
        .next()
        .await
        .expect("pragma row")
        .expect("pragma some")
        .get(0)
        .expect("pragma text");

    println!("journal_mode={journal_mode}");
    for f in &facts {
        println!("{f}");
    }
    println!("sentinel={sentinel}");
    println!("control={control}");

    assert!(
        sentinel_hit,
        "RED BASELINE BROKEN: resolved env VALUE not found on disk — probe is vacuous"
    );
    assert!(
        control_hit,
        "POSITIVE CONTROL absent: the byte search itself does not work"
    );
}
