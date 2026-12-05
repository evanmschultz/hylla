//! `lane prepare`: gives a worktree that worktrunk did not make, such as the stable app's
//! checkout, the build settings a new lane gets, so a plain `cargo` there never builds into
//! `target/` on the boot disk. It runs the one pre-start hook `wt switch --create` runs for a new
//! lane, so claiming the build folder and writing `.hylla/cargo-build.toml` keep one home:
//! `.config/wt.toml` and `hylla-build claim`. It never makes, moves or removes a worktree and
//! deletes nothing.

use std::path::{Path, PathBuf};

use camino::{Utf8Path, Utf8PathBuf};

use crate::cmd::cut::{build_folder, check_build_file, target_dir_in};
use crate::declared::HyllaProgram;
use crate::free::roots_from;
use crate::lanes::{Here, Repo, canonical};
use crate::machine::{BUILD_FILE, BUILD_SIBLINGS, BUILD_VOLUME_VAR, HOOK_FILE, TAURI_FILE};
use crate::name::SessionName;
use crate::rules::{Cmd, Refusal, authorize};
use crate::wt::Wt;
use crate::{Done, Error, Result};

/// The sibling folder the Tauri crate builds in, as xtask's ci-jobs name it.
const TAURI_SIBLING: &str = BUILD_SIBLINGS[0];

pub fn run(cwd: &Utf8Path, name: &str, path: &Utf8Path) -> Result<Done> {
    let name = SessionName::parse(name)?;
    authorize(&name, Cmd::Prepare, None, &HyllaProgram)?;
    let here = Here::find(cwd)?;
    let repo = Repo::load(&here)?;
    let lane = repo.lane(path)?;
    if lane.is_main || lane.is_gate {
        return Err(Refusal::PrepareGateOrMain.into());
    }
    // Registration is written after the claim subprocess exits; keep it in the same
    // lane exclusion as cleanup even when the new target is on a different volume.
    let _hold = crate::lane_lock::hold_or_fail(&lane.git(), &lane.path, "prepare")?;
    let roots = roots_from(std::env::var_os(BUILD_VOLUME_VAR)).map_err(Error::Failed)?;

    let named = build_folder(&lane.path)?;
    let folder = match named {
        Some(folder) if check_build_file(&lane.path).is_ok() && on_volume(&folder, &roots) => {
            println!("{BUILD_FILE} already names {folder}");
            folder
        }
        _ => {
            same_hooks(&repo.main, &lane.path)?;
            let approvals = Wt::at(&repo.main).approvals()?;
            if !(approvals.hooks_may_run() && approvals.has_hooks()) {
                return Err(Refusal::Unapproved {
                    state: approvals.state,
                }
                .into());
            }
            Wt::at(&lane.path).build_hook()?;
            check_build_file(&lane.path)?;
            let folder = build_folder(&lane.path)?.ok_or_else(|| {
                Error::Failed(format!("{}/{BUILD_FILE} names no target-dir", lane.path))
            })?;
            if !on_volume(&folder, &roots) {
                return Err(Error::Failed(format!(
                    "{}/{BUILD_FILE} names {folder}, which is not directly in a build volume ({}); set CASCADE_SCRATCH_ROOT to one, then run lane prepare again",
                    lane.path,
                    roots
                        .iter()
                        .map(|r| r.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
            println!("{BUILD_FILE} names {folder}");
            folder
        }
    };

    let tauri = Utf8PathBuf::from(format!("{folder}{TAURI_SIBLING}"));
    let file = lane.path.join(TAURI_FILE);
    match target_dir_in(&file)? {
        Some(old) if old == tauri => println!("{TAURI_FILE} already names {tauri}"),
        old => {
            std::fs::write(&file, tauri_settings(&tauri)).map_err(|source| Error::Io {
                what: format!("write {file}"),
                source,
            })?;
            match old {
                Some(old) => println!("{TAURI_FILE} names {tauri}, in place of {old}"),
                None => println!("{TAURI_FILE} names {tauri}"),
            }
        }
    }
    Ok(Done::All)
}

/// True when `folder` sits directly in one of `roots`, by real path.
fn on_volume(folder: &Utf8Path, roots: &[PathBuf]) -> bool {
    let real = canonical(folder);
    real.parent()
        .is_some_and(|parent| roots.iter().any(|r| r.as_path() == Path::new(parent)))
}

/// Refuses a worktree whose hook settings differ from the main checkout's: worktrunk approves
/// the main checkout's hook text, and `--yes` would run another text unasked.
fn same_hooks(main: &Utf8Path, lane: &Utf8Path) -> Result<()> {
    let read = |dir: &Utf8Path| std::fs::read(dir.join(HOOK_FILE)).ok();
    if read(main) != read(lane) {
        return Err(Refusal::HooksDiffer {
            path: lane.to_owned(),
        }
        .into());
    }
    Ok(())
}

/// The Tauri crate's settings file: its own build folder beside the checkout's.
fn tauri_settings(folder: &Utf8Path) -> String {
    format!(
        "# Written by lane prepare: the Tauri crate's build folder, beside this checkout's.\n[build]\ntarget-dir = \"{folder}\"\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf8(p: &Path) -> Utf8PathBuf {
        Utf8PathBuf::from_path_buf(std::fs::canonicalize(p).expect("canon")).expect("utf-8")
    }

    #[test]
    fn the_tauri_sibling_is_the_one_xtask_names() {
        assert_eq!(TAURI_SIBLING, "-tauri");
    }

    #[test]
    fn only_a_folder_directly_in_a_root_is_on_the_volume() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = utf8(tmp.path());
        let root = base.join("vol");
        let other = base.join("other");
        for dir in [
            root.join("hylla-build-wt-a"),
            root.join("deep/hylla-build-wt-b"),
            other.join("hylla-build-wt-c"),
        ] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        let roots = vec![root.clone().into_std_path_buf()];
        let cases = [
            ("a folder in the root", root.join("hylla-build-wt-a"), true),
            (
                "a folder deeper down",
                root.join("deep/hylla-build-wt-b"),
                false,
            ),
            (
                "a folder in another place",
                other.join("hylla-build-wt-c"),
                false,
            ),
            ("the root itself", root.clone(), false),
        ];
        for (name, folder, want) in cases {
            assert_eq!(on_volume(&folder, &roots), want, "{name}");
        }
        assert!(!on_volume(&root.join("hylla-build-wt-a"), &[]), "no roots");
    }

    #[test]
    fn the_tauri_settings_name_the_folder_back() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let file = utf8(tmp.path()).join("cargo-tauri.toml");
        let folder = Utf8Path::new("/Volumes/HyllaBuild/hylla-build-wt-x-tauri");
        std::fs::write(&file, tauri_settings(folder)).expect("write");
        assert_eq!(target_dir_in(&file).expect("read").as_deref(), Some(folder));
    }

    #[test]
    fn hook_files_must_match_the_main_checkouts() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = utf8(tmp.path());
        let (main, same, other, none) = (
            base.join("main"),
            base.join("same"),
            base.join("other"),
            base.join("none"),
        );
        for (dir, text) in [
            (&main, Some("[pre-start]\n")),
            (&same, Some("[pre-start]\n")),
            (&other, Some("[pre-start]\nx = \"y\"\n")),
            (&none, None),
        ] {
            std::fs::create_dir_all(dir.join(".config")).expect("mkdir");
            if let Some(text) = text {
                std::fs::write(dir.join(HOOK_FILE), text).expect("write");
            }
        }
        let cases = [
            ("same", &same, true),
            ("other", &other, false),
            ("none", &none, false),
        ];
        for (name, lane, want) in cases {
            assert_eq!(same_hooks(&main, lane).is_ok(), want, "{name}");
        }
    }
}
