#![cfg(unix)]

use std::error::Error;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use camino::Utf8Path;
use hylla_settings::SettingsDb;
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn declared_state(job: &str, state: &str) -> Result<()> {
    if job != "searchmodes" || !matches!(state, "missing" | "malformed") {
        return Err("only searchmodes missing/malformed preparation is allowed".into());
    }
    Ok(())
}

fn data_path(root: &Path, data: &Path) -> Result<PathBuf> {
    if !root.is_absolute()
        || root
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        || data != root.join("hylla-lanetest-searchmodes/data")
    {
        return Err("refusing a data path outside the exact owned readiness job".into());
    }
    Ok(data.join("settings.db"))
}

// One identity check covers the marker, database and any SQLite sidecars.
fn owned_file(path: &Path) -> Result<(u64, u64)> {
    let stat = fs::symlink_metadata(path)?;
    if !stat.is_file() || stat.nlink() != 1 || fs::canonicalize(path)? != path {
        return Err(format!(
            "{}: expected canonical single-link regular file",
            path.display()
        )
        .into());
    }
    Ok((stat.dev(), stat.ino()))
}

fn preflight(state: &str) -> Result<(PathBuf, (u64, u64))> {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or("cannot locate checkout")?;
    // Reuse the tooling's live ownership/holder checks, not a saved success stamp.
    let output = Command::new("node")
        .arg(checkout.join("app/tests/real-app/board-readiness-prepare.mjs"))
        .current_dir(checkout)
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "readiness preflight refused: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let approved: Value = serde_json::from_slice(&output.stdout)?;
    if approved["job"] != "searchmodes"
        || approved["state"] != state
        || approved["preflight_only"] != true
    {
        return Err("wrong readiness preflight result".into());
    }
    let root = Path::new(
        approved["scratch_root"]
            .as_str()
            .ok_or("missing scratch root")?,
    );
    let data = Path::new(approved["data"].as_str().ok_or("missing data path")?);
    let db = data_path(root, data)?;
    if fs::canonicalize(root)? != root || fs::canonicalize(data)? != data {
        return Err("noncanonical readiness root/data".into());
    }
    let root_marker = root.join(".hylla-scratch-root");
    owned_file(&root_marker)?;
    if fs::read_to_string(root_marker)?.trim() != root.to_str().ok_or("non-UTF8 root")? {
        return Err("scratch marker does not name its root".into());
    }
    let job_marker = data
        .parent()
        .ok_or("missing test directory")?
        .join(".hylla-lanetest");
    owned_file(&job_marker)?;
    if fs::read_to_string(job_marker)?.trim() != "searchmodes" {
        return Err("wrong lanetest owner".into());
    }
    let marker = data.join("readiness-fixture.json");
    owned_file(&marker)?;
    let declared: Value = serde_json::from_slice(&fs::read(marker)?)?;
    if declared
        != json!({"job": "searchmodes", "model": "embed_readiness", "card": "readinesskestrel", "state": state})
    {
        return Err("wrong readiness fixture marker/state".into());
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = data.join(format!("settings.db{suffix}"));
        match fs::symlink_metadata(&sidecar) {
            Ok(_) => {
                owned_file(&sidecar)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    let identity = owned_file(&db)?;
    Ok((db, identity))
}

#[tokio::test]
#[ignore = "parent must stop the owned searchmodes app and inspect guards before preparation"]
async fn prepare_board_readiness_fixture() -> Result<()> {
    let job = std::env::var("HYLLA_READINESS_JOB")?;
    let state = std::env::var("HYLLA_READINESS_STATE")?;
    declared_state(&job, &state)?;
    let approved = preflight(&state)?;
    if preflight(&state)? != approved || owned_file(&approved.0)? != approved.1 {
        return Err("readiness path identity changed during preflight".into());
    }
    let db =
        SettingsDb::open(Utf8Path::from_path(&approved.0).ok_or("non-UTF8 settings path")?).await?;
    let mut board = db
        .setting_get("board.search")
        .await?
        .ok_or("app must initialize board.search")?
        .value;
    if board["embeddings"] != false || !board.is_object() {
        return Err("prepare only a fresh keyword-only fixture".into());
    }
    if db.setting_get("models.embed_readiness").await?.is_some() {
        return Err("fixture model must never have been declared".into());
    }
    let values = board
        .as_object_mut()
        .ok_or("board.search must be an object")?;
    for (key, value) in [
        ("embeddings", json!(true)),
        ("embedding_model", json!("embed_readiness")),
        ("similarity_threshold", json!(0.9)),
        ("keyword_weight", json!(1)),
        ("vector_weight", json!(1)),
    ] {
        values.insert(key.to_owned(), value);
    }
    let mut rows = vec![("board.search".to_owned(), board.clone())];
    let malformed = json!({"model": "readiness_loopback/fixture", "embedding_dim": "eight"});
    if state == "malformed" {
        rows.push(("models.embed_readiness".to_owned(), malformed.clone()));
    }
    // The arbitrary-JSON repo permits an invalid typed model without bypassing SQLite checks.
    db.setting_set_all(&rows).await?;
    assert_eq!(
        db.setting_get("board.search")
            .await?
            .ok_or("missing board row after write")?
            .value,
        board
    );
    let model = db.setting_get("models.embed_readiness").await?;
    if state == "missing" {
        assert!(model.is_none());
    } else {
        assert_eq!(
            model.ok_or("missing malformed model after write")?.value,
            malformed
        );
    }
    println!(
        "{}",
        json!({"job": job, "state": state, "prepared": approved.0, "next": "parent launches app, then runs check"})
    );
    Ok(())
}

#[test]
fn rejects_other_jobs_states_and_paths_without_opening_a_database() {
    for job in ["", "dogfood", "searchmodes-other", "../searchmodes"] {
        assert!(declared_state(job, "missing").is_err());
    }
    for state in ["", "valid", "removed", "MISSING"] {
        assert!(declared_state("searchmodes", state).is_err());
    }
    for state in ["missing", "malformed"] {
        assert!(declared_state("searchmodes", state).is_ok());
    }
    let root = Path::new("/declared-scratch");
    for data in [
        "/private/settings.db",
        "/declared-scratch/data",
        "/declared-scratch/hylla-lanetest-dogfood/data",
        "/declared-scratch/hylla-lanetest-searchmodes/data/../data",
    ] {
        assert!(data_path(root, Path::new(data)).is_err());
    }
    assert!(
        data_path(
            Path::new("relative"),
            Path::new("relative/hylla-lanetest-searchmodes/data")
        )
        .is_err()
    );
    assert_eq!(
        data_path(root, &root.join("hylla-lanetest-searchmodes/data")).unwrap(),
        root.join("hylla-lanetest-searchmodes/data/settings.db")
    );
}

#[test]
fn rejects_symlinks_and_multiple_links_without_opening_a_database() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let directory = fs::canonicalize(temp.path())?;
    let file = directory.join("fixture");
    fs::write(&file, b"not a database")?;
    assert!(owned_file(&file).is_ok());
    assert!(owned_file(&directory).is_err());
    let link = directory.join("symbolic");
    std::os::unix::fs::symlink(&file, &link)?;
    assert!(owned_file(&link).is_err());
    fs::hard_link(&file, directory.join("hard"))?;
    assert!(owned_file(&file).is_err());
    Ok(())
}
