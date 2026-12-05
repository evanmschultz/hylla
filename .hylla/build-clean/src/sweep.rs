//! `sweep`: deletes the build folders whose worktree is gone, or with `dry_run` only lists them.
//!
//! Only direct children of the scratch root are judged, by name first: a folder not named the
//! way `claim` or xtask names one is never opened, sized or deleted. A folder is deleted only
//! when every check below agrees; any check that cannot be made keeps the folder and says why.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::process::{Command, ExitStatus};

use camino::{Utf8Path, Utf8PathBuf};

use crate::{
    Error, FOLDER_PREFIX, Result, SIBLING_SUFFIXES, ScratchRoot, io_err, listed_worktrees,
    live_names, read_owner, resolve, size_of, slug,
};

/// Folder names `sweep` never deletes, whatever their markers say. The gate's fixed checkout
/// builds in the `wt-batch3` folders, the main checkout in `hylla-build-main` (it is no claimed
/// worktree), and the developer's Hylla Dev app runs from `hylla-gate-lane-dev-phone-tauri`.
/// That last name is not of the build-folder name form and so is never deleted anyway; naming it
/// here keeps it safe if that form ever widens.
pub const KEEP: &[&str] = &[
    "hylla-gate-lane-dev-phone-tauri",
    "hylla-build-wt-batch3",
    "hylla-build-wt-batch3-tauri",
    "hylla-build-wt-batch3-mobile",
    "hylla-build-main",
    "hylla-build-main-tauri",
    "hylla-build-main-mobile",
];

/// Name prefixes `sweep` never deletes: the stable app's build folders.
pub const KEEP_PREFIXES: &[&str] = &["hylla-stable-"];

/// The macOS `lsof`, by absolute path so no PATH entry can stand in for it.
const LSOF: &str = "/usr/sbin/lsof";

/// True when `name` is a build folder `claim` makes (`hylla-build-<slug>`) or one of its
/// `-tauri`/`-mobile` siblings, which have the same form.
pub fn is_build_name(name: &str) -> bool {
    name.strip_prefix(FOLDER_PREFIX)
        .is_some_and(|rest| slug(rest).is_ok_and(|s| s == rest))
}

/// True when `name` is on the built-in keep list or is one of `extra`.
pub fn is_kept_name(name: &str, extra: &[String]) -> bool {
    KEEP.contains(&name)
        || KEEP_PREFIXES.iter().any(|p| name.starts_with(p))
        || extra.iter().any(|e| e == name)
}

/// What the open-file check found in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenFiles {
    /// No process has a file open in it.
    Clear,
    /// Some process has a file open in it; the text names the processes.
    Some(String),
    /// The check could not be made; the text says why.
    Unknown(String),
}

/// Asks `lsof +D` whether any process has a file open under `folder`. Anything but a clean
/// "nothing open" is `Unknown`, so the caller keeps the folder.
pub fn lsof_open_files(folder: &Utf8Path) -> OpenFiles {
    match Command::new(LSOF)
        .args(["-w", "-t", "+D"])
        .arg(folder)
        .output()
    {
        Ok(out) => read_lsof(out.status, &out.stdout, &out.stderr),
        Err(e) => OpenFiles::Unknown(format!("could not run {LSOF}: {e}")),
    }
}

/// Reads `lsof -t` output. macOS lsof exits 1 for a `+D` search whether or not it found
/// anything, so its exit code alone cannot say "nothing open": stdout decides.
fn read_lsof(status: ExitStatus, stdout: &[u8], stderr: &[u8]) -> OpenFiles {
    let pids: Vec<&str> = std::str::from_utf8(stdout)
        .unwrap_or("?")
        .split_whitespace()
        .collect();
    if !pids.is_empty() {
        return OpenFiles::Some(format!("pids {}", pids.join(",")));
    }
    let said = String::from_utf8_lossy(stderr);
    if matches!(status.code(), Some(0 | 1)) && said.trim().is_empty() {
        return OpenFiles::Clear;
    }
    OpenFiles::Unknown(format!("{LSOF} {status}: {}", said.trim()))
}

/// Why a folder is, or would be, deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gone {
    /// Its marker names a worktree that is gone from disk and that no listed repository has.
    OwnerGone(Utf8PathBuf),
    /// It has no marker and no listed worktree has its name.
    Unmarked,
}

/// Why a folder is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    KeepList,
    Symlink,
    NotDirectory,
    /// Git lists the worktree its marker names.
    OwnerListed(Utf8PathBuf),
    /// The worktree its marker names is still on disk, though no listed repository has it.
    OwnerOnDisk(Utf8PathBuf),
    /// Its name is the build folder, or a sibling of the build folder, of this listed worktree.
    NameLive(Utf8PathBuf),
    InUse(String),
    OpenCheckFailed(String),
    Unreadable(String),
    DeleteFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Deleted(Gone),
    WouldDelete(Gone),
    Kept(Kept),
}

/// One judged folder. `bytes` is measured only for a dry run's candidates: a real sweep does
/// not walk a large tree once to size it and again to delete it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swept {
    pub folder: Utf8PathBuf,
    pub outcome: Outcome,
    pub bytes: Option<u64>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Every judged folder, in name order.
    pub folders: Vec<Swept>,
    /// Root entries that could not be read and were skipped.
    pub notes: Vec<String>,
    /// How many root entries were not judged because their names are not build-folder names.
    pub skipped: usize,
}

pub struct SweepOptions<'a> {
    /// Repositories git is asked about; every repository that owns folders here.
    pub repos: &'a [Utf8PathBuf],
    /// Extra folder names never deleted.
    pub keep: &'a [String],
    pub dry_run: bool,
}

/// Judges every direct child of the root and deletes the gone ones unless `opts.dry_run`.
/// `open_files` is the open-file check; the binary passes `lsof_open_files`.
pub fn sweep(
    root: &ScratchRoot,
    opts: &SweepOptions<'_>,
    open_files: &dyn Fn(&Utf8Path) -> OpenFiles,
) -> Result<SweepReport> {
    let _hold = if opts.dry_run {
        None
    } else {
        Some(root.try_hold()?)
    };
    if opts.repos.is_empty() {
        return Err(Error::NoRepo);
    }
    let mut listed = BTreeSet::new();
    for repo in opts.repos {
        listed.extend(listed_worktrees(repo)?);
    }
    let live = live_names(&listed);
    let mut report = SweepReport::default();
    let mut names = Vec::new();
    for entry in root.path().read_dir_utf8().map_err(io_err(root.path()))? {
        match entry {
            Ok(entry) => names.push(entry.file_name().to_owned()),
            Err(e) => report.notes.push(format!(
                "skipped an unreadable entry of {}: {e}",
                root.path()
            )),
        }
    }
    names.sort();
    for name in names {
        if !is_build_name(&name) && !is_kept_name(&name, opts.keep) {
            report.skipped += 1;
            continue;
        }
        let folder = root.path().join(&name);
        let outcome = match judge(&name, &folder, opts.keep, &listed, &live, open_files) {
            Err(kept) => Outcome::Kept(kept),
            Ok(gone) if opts.dry_run => Outcome::WouldDelete(gone),
            Ok(gone) => match remove_child(root, &folder) {
                Ok(()) => Outcome::Deleted(gone),
                Err(e) => Outcome::Kept(Kept::DeleteFailed(e.to_string())),
            },
        };
        let bytes = match outcome {
            Outcome::WouldDelete(_) => size_of(folder.as_std_path()).ok(),
            _ => None,
        };
        report.folders.push(Swept {
            folder,
            outcome,
            bytes,
        });
    }
    Ok(report)
}

/// `Ok` with the reason when the folder is to be deleted, `Err` with the reason it is kept.
fn judge(
    name: &str,
    folder: &Utf8Path,
    keep: &[String],
    listed: &BTreeSet<Utf8PathBuf>,
    live: &BTreeMap<String, Utf8PathBuf>,
    open_files: &dyn Fn(&Utf8Path) -> OpenFiles,
) -> std::result::Result<Gone, Kept> {
    if is_kept_name(name, keep) {
        return Err(Kept::KeepList);
    }
    let meta = fs::symlink_metadata(folder).map_err(|e| Kept::Unreadable(e.to_string()))?;
    if meta.file_type().is_symlink() {
        return Err(Kept::Symlink);
    }
    if !meta.is_dir() {
        return Err(Kept::NotDirectory);
    }
    // A live worktree builds in the folder its name gives, whatever a marker inside says: a
    // marker copied or moved in from another folder must not get it deleted.
    if let Some(owner) = live_owner_of(name, live) {
        return Err(Kept::NameLive(owner.clone()));
    }
    let gone = match read_owner(folder).map_err(|e| Kept::Unreadable(e.to_string()))? {
        None => Gone::Unmarked,
        Some(owner) => {
            let worktree = resolve(&owner.worktree).map_err(|e| Kept::Unreadable(e.to_string()))?;
            if listed.contains(&worktree) {
                return Err(Kept::OwnerListed(worktree));
            }
            match fs::symlink_metadata(&worktree) {
                Ok(_) => return Err(Kept::OwnerOnDisk(worktree)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Gone::OwnerGone(worktree),
                Err(e) => return Err(Kept::Unreadable(format!("{worktree}: {e}"))),
            }
        }
    };
    match open_files(folder) {
        OpenFiles::Clear => Ok(gone),
        OpenFiles::Some(who) => Err(Kept::InUse(who)),
        OpenFiles::Unknown(why) => Err(Kept::OpenCheckFailed(why)),
    }
}

/// The listed worktree whose build folder, or `-tauri`/`-mobile` sibling, is named `name`.
fn live_owner_of<'a>(
    name: &str,
    live: &'a BTreeMap<String, Utf8PathBuf>,
) -> Option<&'a Utf8PathBuf> {
    let rest = name.strip_prefix(FOLDER_PREFIX)?;
    live.get(rest).or_else(|| {
        SIBLING_SUFFIXES
            .iter()
            .filter_map(|s| rest.strip_suffix(s))
            .find_map(|base| live.get(base))
    })
}

/// Deletes `folder` after checking again that it is a real directory directly under the root,
/// with a build-folder name that is not on the built-in keep list.
fn remove_child(root: &ScratchRoot, folder: &Utf8Path) -> Result<()> {
    if folder.parent() != Some(root.path()) {
        return Err(Error::OutsideRoot(folder.to_owned()));
    }
    let name = folder
        .file_name()
        .ok_or_else(|| Error::NoFolderName(folder.to_owned()))?;
    if !is_build_name(name) || is_kept_name(name, &[]) {
        return Err(Error::NotBuildFolder(folder.to_owned()));
    }
    let meta = fs::symlink_metadata(folder).map_err(io_err(folder))?;
    if meta.file_type().is_symlink() {
        return Err(Error::Symlink(folder.to_owned()));
    }
    if !meta.is_dir() {
        return Err(Error::NotDirectory(folder.to_owned()));
    }
    // std's remove_dir_all removes a symlink inside the tree without following it.
    fs::remove_dir_all(folder).map_err(io_err(folder))
}

impl fmt::Display for Gone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OwnerGone(w) => write!(f, "its worktree {w} is gone and git does not list it"),
            Self::Unmarked => f.write_str("no owner marker, and no listed worktree has its name"),
        }
    }
}

impl fmt::Display for Kept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeepList => f.write_str("on the keep list"),
            Self::Symlink => f.write_str("a symlink, never followed"),
            Self::NotDirectory => f.write_str("not a directory"),
            Self::OwnerListed(w) => write!(f, "git lists its worktree {w}"),
            Self::OwnerOnDisk(w) => write!(
                f,
                "its worktree {w} is still on disk, though no --repo lists it"
            ),
            Self::NameLive(w) => write!(f, "its name is the build folder of listed worktree {w}"),
            Self::InUse(who) => write!(f, "files are open in it ({who})"),
            Self::OpenCheckFailed(why) => write!(f, "the open-file check failed: {why}"),
            Self::Unreadable(why) => write!(f, "unreadable: {why}"),
            Self::DeleteFailed(why) => write!(f, "delete failed: {why}"),
        }
    }
}

impl fmt::Display for Swept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let folder = &self.folder;
        match &self.outcome {
            Outcome::Deleted(why) => write!(f, "deleted {folder}: {why}"),
            Outcome::WouldDelete(why) => match self.bytes {
                Some(bytes) => write!(f, "would delete {folder} {bytes} bytes: {why}"),
                None => write!(f, "would delete {folder}: {why}"),
            },
            Outcome::Kept(why) => write!(f, "kept {folder}: {why}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt as _;

    use super::*;

    #[test]
    fn build_names_are_only_the_form_claim_makes() {
        for name in [
            "hylla-build-wt-x",
            "hylla-build-wt-x-tauri",
            "hylla-build-repo.feat",
        ] {
            assert!(is_build_name(name), "{name}");
        }
        for name in [
            "hylla-build-",
            "hylla-build-Wt-x",
            "hylla-build-.hidden",
            "hylla-build-a b",
            "hylla-gate-lane-x",
            ".DocumentRevisions-V100",
            "left-behind",
        ] {
            assert!(!is_build_name(name), "{name}");
        }
    }

    #[test]
    fn the_keep_list_holds_the_gate_main_stable_and_named_extras() {
        let extra = vec!["hylla-build-wt-mine".to_owned()];
        for name in [
            "hylla-build-wt-batch3",
            "hylla-build-wt-batch3-mobile",
            "hylla-build-main",
            "hylla-stable-dda8-cli",
            "hylla-gate-lane-dev-phone-tauri",
            "hylla-build-wt-mine",
        ] {
            assert!(is_kept_name(name, &extra), "{name}");
        }
        for name in [
            "hylla-build-wt-batch3-copy",
            "hylla-build-wt-x",
            "hylla-stable",
        ] {
            assert!(!is_kept_name(name, &extra), "{name}");
        }
    }

    #[test]
    fn lsof_output_is_read_from_stdout_and_fails_closed() {
        // Exit statuses as wait(2) encodes them: code n is n << 8.
        let exit = |code: i32| ExitStatus::from_raw(code << 8);
        assert_eq!(
            read_lsof(exit(1), b"18645\n", b""),
            OpenFiles::Some("pids 18645".to_owned())
        );
        assert_eq!(read_lsof(exit(1), b"", b""), OpenFiles::Clear);
        assert_eq!(read_lsof(exit(0), b"", b""), OpenFiles::Clear);
        assert!(matches!(
            read_lsof(exit(1), b"", b"lsof 4.91\n usage: [-?abhlnNoOPRtUvVX]"),
            OpenFiles::Unknown(_)
        ));
        assert!(matches!(
            read_lsof(exit(2), b"", b""),
            OpenFiles::Unknown(_)
        ));
        // Killed by a signal: no exit code at all.
        assert!(matches!(
            read_lsof(ExitStatus::from_raw(9), b"", b""),
            OpenFiles::Unknown(_)
        ));
    }

    #[test]
    fn a_folder_named_for_a_live_worktree_or_its_sibling_is_live() {
        let live = BTreeMap::from([("wt-a".to_owned(), Utf8PathBuf::from("/l/wt-a"))]);
        for name in [
            "hylla-build-wt-a",
            "hylla-build-wt-a-tauri",
            "hylla-build-wt-a-mobile",
        ] {
            assert!(live_owner_of(name, &live).is_some(), "{name}");
        }
        for name in [
            "hylla-build-wt-a-api",
            "hylla-build-wt",
            "hylla-build-wt-a-tauri-x",
        ] {
            assert!(live_owner_of(name, &live).is_none(), "{name}");
        }
    }
}
