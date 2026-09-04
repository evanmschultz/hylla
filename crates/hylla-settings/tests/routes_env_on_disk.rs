//! The on-disk lock for `agent_routes.upstream_env_names`: a declared element
//! that is not a variable NAME never reaches `settings.db` bytes, and an element
//! that IS a name does.
//!
//! WHY FILE-BACKED: `SettingsDb::open_in_memory` writes ZERO bytes, so an
//! in-memory refusal test can only assert that no ROW is readable back through
//! the API. That is satisfied by a screen running AFTER the insert with a
//! compensating delete, which leaves the rejected element in the file's freelist,
//! overflow pages or journal. Only a byte scan separates the two.
//!
//! WHY A POSITIVE CONTROL: "absent" is worthless until the same search is shown
//! to find something. The control is a route whose every element parses, written
//! through the same door; its NAME must be findable.
//!
//! NEVER `#[ignore]`: this is a permanent boundary lock, not a probe. Every
//! string here is SYNTHETIC and credential-free.
//!
//! `tests/secret_on_disk.rs` locks the `harness_profiles` env value; this file is
//! its `agent_routes` sibling.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use camino::Utf8PathBuf;
use hylla_settings::{AgentRouteRow, SettingsDb, SettingsError};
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

/// Bytes of the refused element. Past [`hylla_config::EnvVarName`]'s whole-name
/// ceiling AND its per-segment ceiling, so the refusal does not depend on which
/// of the two rules fires first.
const PLACEHOLDER_LEN: usize = 68;

/// A route element that parses, used as the positive control. Underscore-broken,
/// every run short — the shape a real declaration has.
const CONTROL_NAME: &str = "SYNTHETIC_DISK_CONTROL";

/// Byte-offset of `needle` in `hay`. Naive whole-buffer scan: a line/UTF-8 reader
/// would skip freelist + overflow-page residue, which is exactly where a written
/// then deleted element survives.
fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// One artifact's scan verdict; `size = None` means the file does not exist.
struct ArtifactScan {
    name: &'static str,
    placeholder: bool,
    control: bool,
    size: Option<usize>,
}

/// Reads all four artifacts whole and reports placeholder/control presence.
fn scan_artifacts(dir: &Path, placeholder: &str) -> Vec<ArtifactScan> {
    ARTIFACTS
        .into_iter()
        .map(|name| match std::fs::read(dir.join(name)) {
            Ok(bytes) => ArtifactScan {
                name,
                placeholder: find_bytes(&bytes, placeholder.as_bytes()).is_some(),
                control: find_bytes(&bytes, CONTROL_NAME.as_bytes()).is_some(),
                size: Some(bytes.len()),
            },
            Err(_) => ArtifactScan {
                name,
                placeholder: false,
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
                "file={} placeholder={} control={} size={}",
                s.name,
                s.placeholder,
                s.control,
                s.size
                    .map_or(-1_i64, |n| i64::try_from(n).unwrap_or(i64::MAX))
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// A unique-per-run, credential-SHAPED, credential-FREE placeholder of exactly
/// [`PLACEHOLDER_LEN`] bytes. Uniqueness is dep-free (`uuid` is not a
/// dependency) and matters because a fixed literal could be matched by an
/// unrelated byte run and turn a leak into a pass.
fn placeholder() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock >= epoch")
        .as_nanos();
    let mut s = format!("SYNTHETICPLACEHOLDERNOTAVARIABLENAME{nanos}");
    while s.len() < PLACEHOLDER_LEN {
        s.push('X');
    }
    s.truncate(PLACEHOLDER_LEN);
    assert_eq!(s.len(), PLACEHOLDER_LEN, "placeholder width is the fixture");
    s
}

/// Effective `PRAGMA journal_mode`, read on its OWN connection AFTER the scans so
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

/// A route whose `profile_name` names a seeded referent; the foreign key is live,
/// so a route needs one before it can be written at all.
fn route(agent_type: &str, env_names: Vec<String>) -> AgentRouteRow {
    AgentRouteRow {
        agent_type: agent_type.to_owned(),
        kind: "claude-code".to_owned(),
        profile_name: "claude".to_owned(),
        model: "opus".to_owned(),
        base_policy_ref: "packaging/lagom/researcher.toml".to_owned(),
        upstream_command: "claude".to_owned(),
        upstream_args: vec!["-p".to_owned()],
        upstream_env_names: env_names,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

/// THE ORACLE: the refused element reaches NO byte of `settings.db` or of any
/// sidecar, while an accepted NAME written through the same door does.
///
/// The two halves run against ONE file in ONE tempdir, so the control cannot be
/// credited to a different database than the one the refusal was scanned in.
#[tokio::test]
async fn refused_route_env_name_reaches_no_byte_while_an_accepted_name_does() {
    let pasted = placeholder();

    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");

    let db = SettingsDb::open(&path).await.expect("open file-backed");
    db.seed_default_harness_profiles()
        .await
        .expect("seed referents");

    let err = db
        .routes_set(&route(
            "enricher",
            vec![CONTROL_NAME.to_owned(), pasted.clone()],
        ))
        .await
        .expect_err("a non-name element must be refused");
    assert!(
        matches!(
            err,
            SettingsError::InvalidRouteEnvName {
                column: "upstream_env_names",
                position: 1,
                ..
            }
        ),
        "refusal must name the column and the offending position: {err:?}"
    );

    drop(db); // close BEFORE the scan: pending journal state must be settled.

    let refused = scan_artifacts(dir.path(), &pasted);
    let refused_rendered = render(&refused);
    assert!(
        !refused.iter().any(|s| s.placeholder),
        "refused element reached disk: {refused_rendered}"
    );

    // The control enters through the SAME write door, so a search that finds it
    // would have found the placeholder had one been written.
    let db = SettingsDb::open(&path).await.expect("reopen file-backed");
    db.routes_set(&route("enricher", vec![CONTROL_NAME.to_owned()]))
        .await
        .expect("every element parses");
    drop(db);

    let accepted = scan_artifacts(dir.path(), &pasted);
    let accepted_rendered = render(&accepted);
    assert!(
        accepted.iter().any(|s| s.control),
        "POSITIVE CONTROL absent — the byte search itself does not work: {accepted_rendered}"
    );
    assert!(
        !accepted.iter().any(|s| s.placeholder),
        "refused element surfaced after a later write: {accepted_rendered}"
    );

    // Co-located with the scan on purpose: a switch to WAL would relocate bytes
    // into sidecars, and a stale artifact list would turn "not found" into a
    // vacuous pass. Re-audit ARTIFACTS before changing this expectation.
    assert_eq!(
        journal_mode(&path).await,
        "delete",
        "shipped journal mode changed; re-audit ARTIFACTS: {accepted_rendered}"
    );
}
