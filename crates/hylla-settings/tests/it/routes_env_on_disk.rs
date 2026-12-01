//! The on-disk lock for `agent_routes.upstream_env_names`: a declared element
//! that is not a variable NAME never reaches `settings.db` bytes, and an element
//! that IS a name does.
//!
//! WHY FILE-BACKED: `SettingsDb::open_in_memory` writes ZERO bytes, so an
//! in-memory refusal test can only assert that no ROW is readable back through
//! the API — a claim about rows, never about bytes.
//!
//! THE BOUNDS THIS SCAN CARRIES. Each is a live limit on what absence proves;
//! none is closed, and the list is what a reader may rely on:
//!
//! - `SettingsDb`'s connection arms `PRAGMA secure_delete=ON` (`migrate.rs`
//!   `enable_secure_delete`, read-back proven), so SQLite ZEROES a freed cell and
//!   its freed overflow pages. Absence means "never written OR securely erased on
//!   this connection", not "never written": a screen running AFTER the insert
//!   with a compensating delete is invisible here.
//! - Nothing in this file OBSERVES that pragma. A future open path that reached
//!   a write without the migration would falsify the bound above while every
//!   assertion here stayed green.
//! - [`find_bytes`] matches a CONTIGUOUS run, while SQLite cuts an overflow
//!   payload into per-page chunks it need not place in order — so a needle
//!   straddling a chunk boundary is unfindable, and a written element could be
//!   missed. Whether a [`SENTINEL_LEN`] needle falls wholly inside one chunk is a
//!   hazard of the layout, never a fixed offset to reason from.
//! - Each artifact is read and searched on its own, never concatenated, so a
//!   needle split across two artifacts is unfindable.
//! - The overflow control rides `upstream_args`; the refused element rides
//!   `upstream_env_names` one column later, so the two needles sit at
//!   DIFFERENT record offsets and the control re-checks the straddle hazard
//!   for ITS own placement, never for the refused element's. What forecloses a
//!   silent pass at the refused offset is the `expect_err`, not this scan.
//!
//! WHY A POSITIVE CONTROL: "absent" is worthless until the same search is shown
//! to find something. TWO controls, because they answer different questions: an
//! accepted NAME must be findable in the screened column, and an accepted
//! OVERFLOW-length argument must yield its mid-element needle — the second is
//! what makes the negative claim about an overflow-length refusal worth
//! anything.
//!
//! NEVER `#[ignore]`: this is a permanent boundary lock, not a probe. Every
//! string here is SYNTHETIC and credential-free.
//!
//! `tests/it/secret_on_disk.rs` locks the `harness_profiles` env value; this file is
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

/// Bytes of the unique sentinel carried MID-element by [`overflow_element`].
/// Wide enough that an unrelated byte run cannot spell it, short enough to scan
/// for cheaply.
const SENTINEL_LEN: usize = 68;

/// A route element that parses, used as the leaf-cell control. Underscore-broken,
/// every run short — the shape a real declaration has. It rides the SCREENED
/// column, so it is the only control that proves an accepted NAME lands.
const CONTROL_NAME: &str = "SYNTHETIC_DISK_CONTROL";

/// Element width above which no leaf cell can hold the payload locally at ANY
/// shipped `page_size`: SQLite's largest page is 65 536 bytes and a cell's local
/// portion is smaller still, so a wider element is in an overflow chain whatever
/// the database was built with. Guards the overflow control against silently
/// degrading into a leaf-cell one.
const OVERFLOW_MIN: usize = 65_536;

/// Byte-offset of `needle` in `hay`. Naive whole-buffer scan: a line/UTF-8 reader
/// would skip binary page residue, and a written element lands in pages no such
/// reader visits.
fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// One artifact's scan verdict; `size = None` means the file does not exist.
struct ArtifactScan {
    name: &'static str,
    placeholder: bool,
    control: bool,
    overflow_control: bool,
    size: Option<usize>,
}

/// Reads all four artifacts whole and reports sentinel and both control
/// presences.
fn scan_artifacts(dir: &Path, sentinel: &str, control_sentinel: &str) -> Vec<ArtifactScan> {
    ARTIFACTS
        .into_iter()
        .map(|name| match std::fs::read(dir.join(name)) {
            Ok(bytes) => ArtifactScan {
                name,
                placeholder: find_bytes(&bytes, sentinel.as_bytes()).is_some(),
                control: find_bytes(&bytes, CONTROL_NAME.as_bytes()).is_some(),
                overflow_control: find_bytes(&bytes, control_sentinel.as_bytes()).is_some(),
                size: Some(bytes.len()),
            },
            Err(_) => ArtifactScan {
                name,
                placeholder: false,
                control: false,
                overflow_control: false,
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
                "file={} placeholder={} control={} overflow_control={} size={}",
                s.name,
                s.placeholder,
                s.control,
                s.overflow_control,
                s.size
                    .map_or(-1_i64, |n| i64::try_from(n).unwrap_or(i64::MAX))
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// A unique-per-run, credential-SHAPED, credential-FREE sentinel of exactly
/// [`SENTINEL_LEN`] bytes. Uniqueness is dep-free (`uuid` is not a dependency)
/// and matters because a fixed literal could be matched by an unrelated byte run
/// and turn a leak into a pass. `tag` separates the refused needle from the
/// control needle even when two calls read the same clock tick, so one can never
/// be credited for the other.
fn sentinel(tag: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock >= epoch")
        .as_nanos();
    let mut s = format!("SYNTHETIC{tag}NOTAVARIABLENAME{nanos}");
    while s.len() < SENTINEL_LEN {
        s.push('X');
    }
    s.truncate(SENTINEL_LEN);
    assert_eq!(s.len(), SENTINEL_LEN, "sentinel width is the fixture");
    s
}

/// An overflow-length element: ≥100 KB with `sentinel` embedded MID-element, so
/// it cannot sit in whatever page a scrub happens to touch — 50 000 filler bytes
/// each side push it into overflow pages. A short fixture passes for the wrong
/// reason. Used for BOTH needles, so the control's needle sits MID-ELEMENT as the
/// refused one would, at its own record offset and never the refused element's.
/// Mirrors `tests/it/secret_on_disk.rs` `overflow_value`.
fn overflow_element(sentinel: &str) -> String {
    let filler = "f".repeat(50_000);
    format!("{filler}{sentinel}{filler}")
}

/// Effective `PRAGMA journal_mode`, read on a FRESH connection AFTER the scans so
/// the probe cannot create the very sidecars it would be measuring. The mode is
/// per-connection for every mode but WAL, which alone persists in the file
/// header — so this reads the header, never the writing connection's mode.
fn journal_mode(path: &Utf8PathBuf) -> String {
    rusqlite::Connection::open(path.as_std_path())
        .expect("probe open")
        .query_row("PRAGMA journal_mode", (), |row| row.get(0))
        .expect("pragma text")
}

/// A route whose `profile_name` names a seeded referent; the foreign key is live,
/// so a route needs one before it can be written at all. `args` is caller-set
/// because `upstream_args` is stored verbatim and never content-screened
/// (`routes.rs` `AgentRouteRow::upstream_args`), which is what lets an accepted
/// write carry an overflow-length payload of the test's choosing.
fn route(agent_type: &str, args: Vec<String>, env_names: Vec<String>) -> AgentRouteRow {
    AgentRouteRow {
        agent_type: agent_type.to_owned(),
        kind: "claude-code".to_owned(),
        profile_name: Some("claude".to_owned()),
        model: "opus".to_owned(),
        base_policy_ref: "researcher".to_owned(),
        upstream_command: "claude".to_owned(),
        upstream_args: args,
        upstream_env_names: env_names,
        updated_at: OffsetDateTime::UNIX_EPOCH,
        deny_set_ref: None,
        effort: None,
        max_turns: None,
    }
}

/// THE ORACLE: the refused element reaches NO byte of `settings.db` or of any
/// sidecar, while an accepted NAME written through the same door does.
///
/// The two halves run against ONE file in ONE tempdir, so the control cannot be
/// credited to a different database than the one the refusal was scanned in.
#[tokio::test]
async fn refused_route_env_name_reaches_no_byte_while_an_accepted_name_does() {
    let pasted = sentinel("PLACEHOLDER");
    let element = overflow_element(&pasted);
    let control_needle = sentinel("DISKCONTROL");
    let control_arg = overflow_element(&control_needle);

    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");

    let db = SettingsDb::open(&path).await.expect("open file-backed");
    db.seed_default_harness_profiles()
        .await
        .expect("seed referents");

    // Held, not unwrapped: a screen that stopped running makes the call SUCCEED,
    // and asserting its shape first would kill the test at setup and never reach
    // the byte claim. The bytes are the oracle, so they are asserted first.
    let outcome = db
        .routes_set(&route(
            "enricher",
            vec!["-p".to_owned()],
            vec![CONTROL_NAME.to_owned(), element],
        ))
        .await;

    // Scanned while the handle is open too: in WAL the `-wal` and `-shm`
    // sidecars hold the newest pages only until the last connection closes,
    // checkpoints them into the main file and removes them.
    let live = scan_artifacts(dir.path(), &pasted, &control_needle);
    let live_rendered = render(&live);
    assert!(
        !live.iter().any(|s| s.placeholder || s.control),
        "open, WAL sidecars live: a byte of the refused write reached disk: {live_rendered}"
    );
    drop(db);

    let refused = scan_artifacts(dir.path(), &pasted, &control_needle);
    let refused_rendered = render(&refused);
    assert!(
        !refused.iter().any(|s| s.placeholder),
        "refused element reached disk: {refused_rendered}"
    );
    // Nothing accepted has been written yet, so a control byte here is a partial
    // write of the refused vector's element 0 — the one thing this scan can catch.
    assert!(
        !refused.iter().any(|s| s.control),
        "control byte present before any accepted write: {refused_rendered}"
    );

    let err = outcome.expect_err("a non-name element must be refused");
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

    // Both controls enter through the SAME write door, so a search that finds
    // them would have found the placeholder had one been written. The overflow
    // control rides `upstream_args`, the one column stored verbatim, so it needs
    // no production change to carry a payload the screened column would refuse.
    let db = SettingsDb::open(&path).await.expect("reopen file-backed");
    db.routes_set(&route(
        "enricher",
        vec!["-p".to_owned(), control_arg.clone()],
        vec![CONTROL_NAME.to_owned()],
    ))
    .await
    .expect("every element parses");
    let live = scan_artifacts(dir.path(), &pasted, &control_needle);
    let live_rendered = render(&live);
    assert!(
        live.iter().any(|s| s.control),
        "open, WAL sidecars live: POSITIVE CONTROL absent: {live_rendered}"
    );
    assert!(
        !live.iter().any(|s| s.placeholder),
        "open, WAL sidecars live: refused element surfaced: {live_rendered}"
    );
    drop(db);

    let accepted = scan_artifacts(dir.path(), &pasted, &control_needle);
    let accepted_rendered = render(&accepted);
    assert!(
        accepted.iter().any(|s| s.control),
        "POSITIVE CONTROL absent — the byte search itself does not work: {accepted_rendered}"
    );
    // The claim the refusal rests on: a SENTINEL_LEN needle written MID-element
    // into an overflow chain is findable. Both halves are one assertion because
    // either alone is satisfiable for the wrong reason — a found needle from a
    // leaf cell says nothing about overflow, and a wide element nobody finds says
    // nothing about the search.
    assert!(
        control_arg.len() >= OVERFLOW_MIN && accepted.iter().any(|s| s.overflow_control),
        "OVERFLOW CONTROL absent — a mid-overflow needle of SENTINEL_LEN is not \
         findable, so the refusal's absence proves nothing: control_arg_len={} {accepted_rendered}",
        control_arg.len()
    );
    assert!(
        !accepted.iter().any(|s| s.placeholder),
        "refused element surfaced after a later write: {accepted_rendered}"
    );

    // Co-located with the scan on purpose: WAL puts bytes in the `-wal` and
    // `-shm` sidecars ARTIFACTS scans, and another mode's sidecars would turn
    // "not found" into a vacuous pass. WAL is the one mode the file header
    // records, so this bounds the header only — a writer-side switch to
    // memory/off/truncate/persist is per-connection and invisible here.
    // Re-audit ARTIFACTS before changing it.
    assert_eq!(
        journal_mode(&path),
        "wal",
        "shipped journal mode changed; re-audit ARTIFACTS: {accepted_rendered}"
    );
}
