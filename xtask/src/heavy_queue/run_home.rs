//! Each run's owned folders on disk: its `CARGO_HOME`, its `HOME` and its `TMPDIR`
//! ([`RunHome`]), under the service's `state_dir`, so no run reads or writes the operator's Cargo
//! home, home or temporary folder, and no two runs share a writable folder. The service makes them
//! fresh and owner-only when the run is admitted, after its slot claim is recorded, and removes
//! them once that claim is recorded free; a run whose end is uncertain keeps them with its claim.
//! Nothing is copied into them and nothing is fetched for them: a job that would need a registry or
//! a cache in its Cargo home has no verified offline inputs and never runs.
//!
//! The run's folder holds an owner file naming the run that made it, written before anything else
//! inside it. Removal and the start-up sweep take only a folder whose owner file names the run they
//! act for, so a leftover that a make refused, or a folder no run of this service made, is never
//! deleted: it stays for the operator, with why.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::durable;
use super::request::{RUN_HOMES_DIR, RunHome};

/// The mode of the run's folder, its `CARGO_HOME` and its `TMPDIR`: the service's user only.
const PRIVATE: u32 = 0o700;
/// The mode of the run's `HOME`: empty, and kept so.
const READ_ONLY: u32 = 0o500;
/// The file in the run's folder that names the run that made it.
pub const OWNER_FILE: &str = "owner";
/// The prefix of every run's folder name under its holder's folder.
const KEY_PREFIX: &str = "key-";

/// Makes `home`'s folders for the run `owner`: its holder's folder and the folder of all runs
/// when missing, then the run's own folder with its owner file, its `CARGO_HOME`, its `TMPDIR`
/// and its `HOME`, each new. A shared folder made new is synced into its parent, the holder's
/// folder once the run's folder is in it, and the run's folder once its owner file is. Anything already at the run's folder fails the make,
/// so a run never takes over another's folders or a leftover.
pub fn create(home: &RunHome, owner: &str) -> Result<(), String> {
    let holder = home
        .root
        .parent()
        .ok_or_else(|| format!("{} has no parent", home.root.display()))?;
    let all = holder
        .parent()
        .ok_or_else(|| format!("{} has no parent", holder.display()))?;
    if shared_folder(all)? {
        let state_dir = all
            .parent()
            .ok_or_else(|| format!("{} has no parent", all.display()))?;
        sync_folder(state_dir)?;
    }
    if shared_folder(holder)? {
        sync_folder(all)?;
    }
    fresh(&home.root, PRIVATE)?;
    sync_folder(holder)?;
    write_owner(&home.root, owner)?;
    fresh(&home.cargo_home(), PRIVATE)?;
    fresh(&home.tmp(), PRIVATE)?;
    fresh(&home.home(), READ_ONLY)
}

/// Removes `home`'s folders, made for the run `owner`, and its holder's folder when that is left
/// empty. Folders already gone are fine. A run's folder that is not a folder, or whose owner file
/// is missing or names another run, is left for the operator, with why.
pub fn remove(home: &RunHome, owner: &str) -> Result<(), String> {
    match fs::symlink_metadata(&home.root) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "{} is not a folder, so it is left in place",
                home.root.display()
            ));
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{} cannot be read ({e})", home.root.display())),
    }
    let found = read_owner(&home.root)?;
    if found != owner {
        return Err(format!(
            "{} was made for {found}, not {owner}, so it is left in place",
            home.root.display()
        ));
    }
    // The read-only HOME gets its owner's write back, so whatever a job left in it can go too.
    let inner = home.home();
    if fs::symlink_metadata(&inner).is_ok_and(|meta| meta.is_dir()) {
        fs::set_permissions(&inner, fs::Permissions::from_mode(PRIVATE))
            .map_err(|e| format!("cannot make {} writable: {e}", inner.display()))?;
    }
    fs::remove_dir_all(&home.root)
        .map_err(|e| format!("cannot remove {}: {e}", home.root.display()))?;
    if let Some(holder) = home.root.parent() {
        // Another run of the holder may still hold its folder there; then this one stays.
        let _ = fs::remove_dir(holder);
    }
    Ok(())
}

/// What the start-up sweep did with one run's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Swept {
    /// Removed: its owner's claim is no longer open.
    Removed { root: PathBuf, owner: String },
    /// Left in place for the operator, with why.
    Left { root: PathBuf, why: String },
}

/// Removes every run folder under `state_dir` whose owner file names a run for which
/// `claim_open` is false: a run whose record is gone, or whose claim is recorded free, so its
/// own removal never happened (a crash between the two, or a removal that failed). A folder whose
/// owner's claim is still open stays without a word; anything else that cannot be proven a run's
/// own is left and reported.
pub fn sweep(state_dir: &Path, claim_open: impl Fn(&str) -> bool) -> Vec<Swept> {
    let all = state_dir.join(RUN_HOMES_DIR);
    let mut swept = Vec::new();
    let left = |root: &Path, why: String| Swept::Left {
        root: root.to_path_buf(),
        why,
    };
    let holders = match fs::read_dir(&all) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return swept,
        Err(e) => return vec![left(&all, format!("cannot be read ({e})"))],
    };
    for holder in holders {
        let holder = match holder {
            Ok(entry) => entry.path(),
            Err(e) => {
                swept.push(left(&all, format!("cannot be read ({e})")));
                continue;
            }
        };
        if !fs::symlink_metadata(&holder).is_ok_and(|meta| meta.is_dir()) {
            swept.push(left(&holder, "is not a folder".into()));
            continue;
        }
        let runs = match fs::read_dir(&holder) {
            Ok(entries) => entries,
            Err(e) => {
                swept.push(left(&holder, format!("cannot be read ({e})")));
                continue;
            }
        };
        for run in runs {
            let root = match run {
                Ok(entry) => entry.path(),
                Err(e) => {
                    swept.push(left(&holder, format!("cannot be read ({e})")));
                    continue;
                }
            };
            let named = root
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(KEY_PREFIX));
            if !named {
                swept.push(left(&root, "is no run's folder".into()));
                continue;
            }
            let owner = match read_owner(&root) {
                Ok(owner) => owner,
                Err(why) => {
                    swept.push(left(&root, why));
                    continue;
                }
            };
            if claim_open(&owner) {
                continue;
            }
            let home = RunHome { root: root.clone() };
            swept.push(match remove(&home, &owner) {
                Ok(()) => Swept::Removed { root, owner },
                Err(why) => left(&root, why),
            });
        }
    }
    swept
}

/// Writes the owner file in the new run folder `root`, owner-only and never over another, and
/// syncs `root` once the file is in place, so the file's name lasts as well as its bytes.
fn write_owner(root: &Path, owner: &str) -> Result<(), String> {
    let path = root.join(OWNER_FILE);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("cannot make {}: {e}", path.display()))?;
    file.write_all(owner.as_bytes())
        .and_then(|()| durable::sync_file(&file))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    sync_folder(root)
}

/// Syncs the entries of the folder `dir`, so a name made in it lasts.
fn sync_folder(dir: &Path) -> Result<(), String> {
    durable::sync_dir(dir).map_err(|e| format!("cannot sync {}: {e}", dir.display()))
}

/// The run the owner file in `root` names.
fn read_owner(root: &Path) -> Result<String, String> {
    let path = root.join(OWNER_FILE);
    match fs::read_to_string(&path) {
        Ok(owner) if !owner.is_empty() => Ok(owner),
        Ok(_) => Err(format!("{} names no run", path.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Err(format!(
            "{} has no {OWNER_FILE} file, so no run of this service made it; it is left in place",
            root.display()
        )),
        Err(e) => Err(format!("{} cannot be read ({e})", path.display())),
    }
}

/// A folder several runs share: made owner-only when missing, and refused when it is anything
/// but a real folder, such as a link that would lead the runs' folders elsewhere. True when it
/// made the folder.
fn shared_folder(dir: &Path) -> Result<bool, String> {
    match DirBuilder::new().mode(PRIVATE).create(dir) {
        Ok(()) => set_mode(dir, PRIVATE).map(|()| true),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(dir)
                .map_err(|e| format!("{} cannot be read ({e})", dir.display()))?;
            if meta.is_dir() {
                Ok(false)
            } else {
                Err(format!("{} is not a folder", dir.display()))
            }
        }
        Err(e) => Err(format!("cannot make {}: {e}", dir.display())),
    }
}

/// Makes `dir` new, with exactly `mode`, whatever the umask.
fn fresh(dir: &Path, mode: u32) -> Result<(), String> {
    DirBuilder::new()
        .mode(PRIVATE)
        .create(dir)
        .map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists => format!(
                "{} already exists; a run's owned folders are made fresh",
                dir.display()
            ),
            _ => format!("cannot make {}: {e}", dir.display()),
        })?;
    set_mode(dir, mode)
}

fn set_mode(dir: &Path, mode: u32) -> Result<(), String> {
    fs::set_permissions(dir, fs::Permissions::from_mode(mode))
        .map_err(|e| format!("cannot set the mode of {}: {e}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn home_in(state: &Path) -> RunHome {
        RunHome::of(state, "ada", "k1")
    }

    #[test]
    fn the_owner_file_with_real_syncs_flushes_the_file_and_every_folder_it_made_a_name_in() {
        let tmp = tempfile::tempdir().unwrap();
        let home = home_in(tmp.path());
        let _real = durable::real_syncs();
        let before = durable::counts();
        create(&home, "r1").unwrap();
        assert_eq!(
            durable::since(before),
            durable::Counts {
                real_files: 1,
                real_dirs: 4,
                ..durable::Counts::default()
            },
            "the owner file, the run's folder, the holder's folder, the folder of all runs and \
             the state folder are the syncs a first run's folders make"
        );
        remove(&home, "r1").unwrap();
    }

    #[test]
    fn a_second_run_of_a_holder_syncs_only_its_own_folder_and_the_holder_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let first = home_in(tmp.path());
        create(&first, "r1").unwrap();
        let second = RunHome::of(tmp.path(), "ada", "k2");
        let _real = durable::real_syncs();
        let before = durable::counts();
        create(&second, "r2").unwrap();
        assert_eq!(
            durable::since(before),
            durable::Counts {
                real_files: 1,
                real_dirs: 2,
                ..durable::Counts::default()
            },
            "shared folders already in place are not synced again"
        );
        remove(&second, "r2").unwrap();
        remove(&first, "r1").unwrap();
    }

    #[test]
    fn the_folders_are_made_new_private_and_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let home = home_in(tmp.path());
        create(&home, "r1").unwrap();
        assert_eq!(mode(&home.root), 0o700);
        assert_eq!(mode(&home.cargo_home()), 0o700);
        assert_eq!(mode(&home.tmp()), 0o700);
        assert_eq!(mode(&home.home()), 0o500);
        assert_eq!(mode(home.root.parent().unwrap()), 0o700);
        assert_eq!(mode(&home.root.join(OWNER_FILE)), 0o600);
        assert_eq!(
            fs::read_to_string(home.root.join(OWNER_FILE)).unwrap(),
            "r1"
        );
        for dir in [home.cargo_home(), home.tmp(), home.home()] {
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "{}", dir.display());
        }
        remove(&home, "r1").unwrap();
    }

    #[test]
    fn a_folder_already_there_is_never_taken_over_nor_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = home_in(tmp.path());
        fs::create_dir_all(home.cargo_home()).unwrap();
        fs::write(home.cargo_home().join("config.toml"), "").unwrap();
        let why = create(&home, "r2").unwrap_err();
        assert!(why.contains("made fresh"), "{why}");
        assert!(
            !home.root.join(OWNER_FILE).exists(),
            "no owner file was written"
        );
        // The run whose make was refused cannot remove what it never made.
        let why = remove(&home, "r2").unwrap_err();
        assert!(why.contains("left in place"), "{why}");
        assert!(
            home.cargo_home().join("config.toml").exists(),
            "nothing was removed"
        );
        // Nor can a run other than the one the owner file names.
        fs::write(home.root.join(OWNER_FILE), "r1").unwrap();
        let why = remove(&home, "r2").unwrap_err();
        assert!(why.contains("made for r1, not r2"), "{why}");
        assert!(home.cargo_home().join("config.toml").exists());
        remove(&home, "r1").unwrap();
        assert!(!home.root.exists());
    }

    #[test]
    fn a_link_in_place_of_a_shared_folder_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let state = tmp.path().join("state");
        fs::create_dir(&state).unwrap();
        std::os::unix::fs::symlink(&elsewhere, state.join("homes")).unwrap();
        let why = create(&home_in(&state), "r1").unwrap_err();
        assert!(why.contains("is not a folder"), "{why}");
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    #[test]
    fn removal_takes_what_a_job_wrote_and_the_empty_holder_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let home = home_in(tmp.path());
        create(&home, "r1").unwrap();
        fs::create_dir_all(home.cargo_home().join("registry")).unwrap();
        fs::write(home.cargo_home().join("registry").join("x"), "x").unwrap();
        fs::write(home.tmp().join("t"), "t").unwrap();
        remove(&home, "r1").unwrap();
        assert!(!home.root.exists());
        assert!(!home.root.parent().unwrap().exists());
        assert!(tmp.path().join("homes").is_dir());
        remove(&home, "r1").unwrap();
    }

    #[test]
    fn removal_keeps_another_run_of_the_same_holder() {
        let tmp = tempfile::tempdir().unwrap();
        let first = home_in(tmp.path());
        let second = RunHome::of(tmp.path(), "ada", "k2");
        create(&first, "r1").unwrap();
        create(&second, "r2").unwrap();
        remove(&first, "r1").unwrap();
        assert!(second.home().is_dir());
        remove(&second, "r2").unwrap();
    }

    #[test]
    fn the_sweep_takes_only_folders_whose_owners_claim_is_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path();
        assert!(
            sweep(state, |_| true).is_empty(),
            "no folder of all runs yet"
        );
        let closed = RunHome::of(state, "ada", "k1");
        let open = RunHome::of(state, "ada", "k2");
        let unowned = RunHome::of(state, "bo", "k1");
        create(&closed, "r1").unwrap();
        create(&open, "r2").unwrap();
        fs::create_dir_all(unowned.cargo_home()).unwrap();
        let stray = state.join(RUN_HOMES_DIR).join("ada").join("stray");
        fs::create_dir(&stray).unwrap();
        let swept = sweep(state, |owner| owner == "r2");
        assert!(!closed.root.exists());
        assert!(open.home().is_dir(), "an open claim keeps its folders");
        assert!(
            unowned.cargo_home().is_dir(),
            "an unowned folder is never removed"
        );
        assert!(stray.is_dir());
        assert_eq!(swept.len(), 3, "{swept:?}");
        assert!(swept.contains(&Swept::Removed {
            root: closed.root.clone(),
            owner: "r1".into(),
        }));
        let left: Vec<&PathBuf> = swept
            .iter()
            .filter_map(|s| match s {
                Swept::Left { root, .. } => Some(root),
                Swept::Removed { .. } => None,
            })
            .collect();
        assert!(left.contains(&&unowned.root), "{swept:?}");
        assert!(left.contains(&&stray), "{swept:?}");
    }
}
