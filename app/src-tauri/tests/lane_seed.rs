//! Seeds a run's card into a lane test app's data dir, so a person can see a
//! run's card on a real app (a phone included) without declaring a workflow or
//! starting any agent.
//!
//! WHY ITS OWN BINARY: the gate's real-app tier runs every ignored test in the
//! `real_app_*` binaries it names. The seeder is ignored because it needs a
//! declared data dir, and in a `real_app_*` binary the tier ran it with none
//! and it failed. No gate step runs this binary's ignored tests, so it runs
//! only when a person asks for it by name.

mod run_card;

use run_card::seed_run_card;

/// The variable naming the data dir [`seed_a_run_card_into_a_declared_data_dir`]
/// writes into.
const SEED_DATA_DIR: &str = "HYLLA_SEED_DATA_DIR";

/// `dir` when it is a lane test app's data dir, `<root>/hylla-lanetest-<job>/data`,
/// whose test dir `lanetest.py` minted and whose root is the declared scratch
/// root; otherwise why not.
///
/// WHY ALL OF THESE: the seeder writes into whatever `work.db` it is pointed
/// at, and the developer's own board is a `work.db` too. Each check is one a
/// real or user data dir fails: it is not named `data` under a
/// `hylla-lanetest-<job>` dir, that dir carries no `.hylla-lanetest` marker
/// naming its job (only `lanetest.ensure` writes one), or its parent is not the
/// root `CASCADE_SCRATCH_ROOT` declares and `reap.py init-root` marked. The
/// path is resolved first, so a symlink cannot dress another dir up as one.
fn lane_test_data_dir(dir: &str) -> Result<std::path::PathBuf, String> {
    use std::path::{Path, PathBuf};

    let given = Path::new(dir);
    if !given.is_dir() {
        return Err(format!(
            "{SEED_DATA_DIR}={dir} is not an existing directory"
        ));
    }
    let data = std::fs::canonicalize(given).map_err(|e| format!("{SEED_DATA_DIR}={dir}: {e}"))?;
    if data.file_name().and_then(|n| n.to_str()) != Some("data") {
        return Err(format!(
            "{} is not a lane test app's `data` dir",
            data.display()
        ));
    }
    let test_dir: PathBuf = data.parent().ok_or("a data dir with no parent")?.to_owned();
    let job = test_dir
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix("hylla-lanetest-"))
        .filter(|job| {
            !job.is_empty()
                && job
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        .ok_or_else(|| format!("{} is not a `hylla-lanetest-<job>` dir", test_dir.display()))?
        .to_owned();
    let marker = test_dir.join(".hylla-lanetest");
    let named = std::fs::read_to_string(&marker)
        .map_err(|e| format!("{}: {e}; lanetest did not mint this dir", marker.display()))?;
    if named.trim() != job {
        return Err(format!(
            "{} names job `{}`, not `{job}`",
            marker.display(),
            named.trim()
        ));
    }
    let root: PathBuf = test_dir
        .parent()
        .ok_or("a test dir with no parent")?
        .to_owned();
    let declared = std::env::var("CASCADE_SCRATCH_ROOT")
        .map_err(|_| "CASCADE_SCRATCH_ROOT is not set: no scratch root is declared".to_owned())?;
    let declared = std::fs::canonicalize(&declared)
        .map_err(|e| format!("CASCADE_SCRATCH_ROOT={declared}: {e}"))?;
    if root != declared {
        return Err(format!(
            "{} is not under the declared scratch root {}",
            data.display(),
            declared.display()
        ));
    }
    let root_marker = root.join(".hylla-scratch-root");
    let named = std::fs::read_to_string(&root_marker).map_err(|e| {
        format!(
            "{}: {e}; the scratch root is not marked",
            root_marker.display()
        )
    })?;
    if Path::new(named.trim()) != root {
        return Err(format!(
            "{} names {}, not this root",
            root_marker.display(),
            named.trim()
        ));
    }
    Ok(data)
}

#[test]
fn a_seed_dir_outside_a_lane_test_dir_is_refused() {
    let scratch = tempfile::tempdir().expect("dir");
    let data = scratch.path().join("data");
    std::fs::create_dir(&data).expect("data dir");
    let why = lane_test_data_dir(data.to_str().expect("utf8")).expect_err("refused");
    assert!(why.contains("hylla-lanetest-"), "{why}");
    let why = lane_test_data_dir(&scratch.path().join("absent").display().to_string())
        .expect_err("refused");
    assert!(why.contains(SEED_DATA_DIR), "{why}");
}

/// Seeds the run's card [`seed_run_card`] writes into a lane test app's data
/// dir.
///
/// WHY NO LOCK: `WorkGraph::open_at` opens `work.db` in WAL mode under the
/// declared write-contention policy (`storage.write`: 5000 ms busy wait, 8
/// attempts by default). A running app reading the board does not block this
/// write; one writing at the same moment makes it wait, then fail loud as
/// busy, never corrupt. A running app may not draw the card until it next
/// reads the board, so seed before the app starts. The keys are fixed, so a
/// second seed into one dir fails loud as already existing.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes into a lane test data dir: run with --run-ignored and HYLLA_SEED_DATA_DIR"]
async fn seed_a_run_card_into_a_declared_data_dir() {
    let dir = std::env::var(SEED_DATA_DIR).unwrap_or_else(|_| {
        panic!(
            "{SEED_DATA_DIR} is not set: name a lane test app's data dir, \
             <root>/hylla-lanetest-<job>/data"
        )
    });
    let data = lane_test_data_dir(&dir).unwrap_or_else(|why| panic!("refusing to seed: {why}"));
    let (key, id) = seed_run_card(&data).await;
    println!(
        "seeded {}: card key {key}, node id {id}",
        data.join("work.db").display()
    );
}
