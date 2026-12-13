//! Only the two destructive lane policies are accepted. The same paths passed to the
//! guard are the paths consumed by the policy; no second command-line parser chooses them.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::build_empty::{self, Lsof, Open, OpenCheck as _};
use crate::build_trim;

fn hold_volume(root: &Path) -> Result<std::fs::File> {
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
    let file = std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(root)?;
    file.try_lock()?;
    let held = file.metadata()?;
    let named = std::fs::symlink_metadata(root)?;
    anyhow::ensure!(
        (held.dev(), held.ino()) == (named.dev(), named.ino()),
        "volume changed"
    );
    Ok(file)
}

fn verifier(
    main: &Path,
    lane: &str,
    base: &Path,
    operation: &str,
    targets: &[PathBuf],
) -> std::process::Command {
    let mut verifier = std::process::Command::new("/Volumes/HyllaBuild/lane-bin/lane");
    verifier
        .arg("check-cleanup-request-scope")
        .arg(main)
        .arg(lane)
        .arg(base)
        .arg(operation)
        .args(targets);
    verifier
}

/// Every lane command replaces the lock file's contents under this same lock.
/// Only the request matching stdin and the complete invocation can become a receipt.
fn consume(
    lock: &Path,
    digest: &str,
    main: &Path,
    args: &[String],
    now: impl FnOnce() -> Result<u64>,
) -> Result<std::fs::File> {
    use std::io::{Read as _, Seek as _, Write as _};
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut file = std::fs::File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(lock)?;
    anyhow::ensure!(file.metadata()?.is_file(), "not a lane lock");
    file.try_lock()?;
    let mut state = String::new();
    (&mut file).take(65537).read_to_string(&mut state)?;
    // Any acquisition interrupts the handoff, even a worker that fails validation.
    file.set_len(0)?;
    file.rewind()?;
    anyhow::ensure!(state.len() <= 65536, "oversized cleanup request");
    let (holder, record) = state
        .split_once('\n')
        .ok_or_else(|| anyhow::anyhow!("no cleanup request"))?;
    let (issued_digest, issued, issued_main, issued_args): (String, u64, String, Vec<String>) =
        serde_json::from_str(record)?;
    anyhow::ensure!(
        digest == issued_digest
            && main.to_str() == Some(issued_main.as_str())
            && args == issued_args
            && now()?.checked_sub(issued).is_some_and(|age| age < 300),
        "cleanup request expired or does not match"
    );
    write!(file, "{holder}\nused {digest}")?;
    Ok(file)
}

pub(crate) fn run(main: &Path, args: &[String]) -> Result<i32> {
    let [lane, base, command, rest @ ..] = args else {
        bail!("missing cleanup scope");
    };
    let (folders, empty) = match (command.as_str(), rest) {
        ("build-trim", [_, delete]) if delete == "--delete" => (&rest[..1], false),
        ("build-empty", [paths @ .., delete, skip])
            if !paths.is_empty() && delete == "--delete" && skip == "--skip-busy" =>
        {
            (paths, true)
        }
        _ => bail!("unknown scoped cleanup arguments"),
    };
    let targets: Vec<_> = folders.iter().map(PathBuf::from).collect();
    use std::io::Read as _;
    let base = Path::new(base);
    let root = base.parent().ok_or_else(|| anyhow::anyhow!("no volume"))?;
    let approved = match std::env::var_os("LANE_BUILD_VOLUME") {
        Some(value) => Path::new(&value).is_absolute() && std::fs::canonicalize(value)? == root,
        None => build_empty::ROOTS.iter().any(|p| Path::new(p) == root),
    };
    anyhow::ensure!(approved, "not an approved volume");
    let checked_lock = || -> Result<PathBuf> {
        let verdict = verifier(main, lane, base, command, &targets)
            .stdin(std::process::Stdio::null())
            .output()?;
        anyhow::ensure!(
            verdict.status.success(),
            "cleanup scope refused: {}",
            String::from_utf8_lossy(&verdict.stderr).trim()
        );
        Ok(PathBuf::from(
            std::str::from_utf8(&verdict.stdout)?
                .strip_suffix('\n')
                .ok_or_else(|| anyhow::anyhow!("no checked lane lock"))?,
        ))
    };
    let lock = checked_lock()?;
    let mut id = [0; 32];
    std::io::stdin().read_exact(&mut id)?;
    use std::io::Write as _;
    let mut hash = std::process::Command::new("git")
        .current_dir(main)
        .args(["hash-object", "--stdin"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()?;
    hash.stdin
        .take()
        .ok_or_else(|| anyhow::anyhow!("no hash input"))?
        .write_all(&id)?;
    let hash = hash.wait_with_output()?;
    anyhow::ensure!(hash.status.success(), "cannot hash cleanup request");
    let held_lane = consume(
        &lock,
        std::str::from_utf8(&hash.stdout)?.trim(),
        main,
        args,
        || {
            Ok(std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs())
        },
    )?;
    guarded_policy(main, root, &targets, empty, || {
        use std::os::unix::fs::MetadataExt as _;
        let current = std::fs::symlink_metadata(checked_lock()?)?;
        let held = held_lane.metadata()?;
        anyhow::ensure!(
            (current.dev(), current.ino()) == (held.dev(), held.ino()),
            "lane lock changed"
        );
        Ok(())
    })
}

pub(super) fn guarded_policy(
    main: &Path,
    root: &Path,
    targets: &[PathBuf],
    empty: bool,
    verify: impl FnOnce() -> Result<()>,
) -> Result<i32> {
    let _volume = hold_volume(root)?;
    verify()?;
    if empty {
        return build_empty::scoped(root, targets);
    }
    match Lsof.check(&targets[0]) {
        Open::Clear => build_trim::scoped(main, &targets[0])?,
        Open::Some(who) => bail!("a process has a file open in it: {who}"),
        Open::Unknown(why) => bail!("lsof could not tell: {why}"),
    }
    Ok(0)
}

#[cfg(test)]
pub(crate) fn explain_lock_error(path: &Path, error: anyhow::Error) -> anyhow::Error {
    use std::fmt::Write as _;
    use std::process::Command;
    if !matches!(
        error.downcast_ref::<std::fs::TryLockError>(),
        Some(std::fs::TryLockError::WouldBlock)
    ) {
        return error;
    }
    // These probes run only after an unexpected lock failure, outside any spawn guard.
    let mut report = format!(
        "{error}; candidate openers of {} (not proof of ownership):",
        path.display()
    );
    match Command::new("/usr/sbin/lsof")
        .args(["-nP", "-Fpcfl", "--"])
        .arg(path)
        .output()
    {
        Ok(list) => {
            let fields = String::from_utf8_lossy(&list.stdout);
            let _ = write!(report, "\nlsof {}: {fields}", list.status);
            for pid in fields
                .lines()
                .filter_map(|line| line.strip_prefix('p')?.parse::<u32>().ok())
            {
                match Command::new("/bin/ps")
                    .args(["-o", "pid=,ppid=,comm=", "-p", &pid.to_string()])
                    .output()
                {
                    Ok(row) => {
                        let _ = write!(
                            report,
                            "\nps {pid} {}: {}",
                            row.status,
                            String::from_utf8_lossy(&row.stdout).trim()
                        );
                    }
                    Err(e) => {
                        let _ = write!(report, "\nps {pid}: {e}");
                    }
                }
            }
        }
        Err(e) => {
            let _ = write!(report, "\nlsof: {e}");
        }
    }
    error.context(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_request_accepts_only_the_exact_scope_once() {
        let tmp = tempfile::tempdir().unwrap();
        let lock = tmp.path().join("lane.lock");
        let args = ["lane", "base", "build-trim", "base", "--delete"].map(str::to_owned);
        let main = tmp.path();
        let issue = |digest| {
            let record = serde_json::to_string(&(digest, 10, main, &args)).unwrap();
            std::fs::write(&lock, format!("free pid 1 since now\n{record}")).unwrap();
        };
        issue("first");
        assert!(consume(&lock, "first", main, &args, || Ok(310)).is_err());
        for i in 0..args.len() {
            issue("first");
            let mut changed = args.clone();
            changed[i].push('x');
            assert!(consume(&lock, "first", main, &changed, || Ok(11)).is_err());
        }
        issue("replacement");
        assert!(consume(&lock, "first", main, &args, || Ok(11)).is_err());
        assert!(consume(&lock, "replacement", main, &args, || Ok(11)).is_err());
        issue("fresh");
        let held = consume(&lock, "fresh", main, &args, || Ok(11))
            .map_err(|e| explain_lock_error(&lock, e))
            .unwrap();
        assert!(matches!(
            std::fs::File::open(&lock).unwrap().try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(held);
        assert!(consume(&lock, "fresh", main, &args, || Ok(11)).is_err());
    }

    #[test]
    fn a_cleanup_request_is_busy_only_while_a_child_holds_its_lock() {
        use std::os::unix::fs::MetadataExt as _;
        use std::process::{Command, Stdio};

        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path();
        let lock = main.join("lane.lock");
        let args = ["lane", "base", "build-trim", "base", "--delete"].map(str::to_owned);
        let record = serde_json::to_string(&("fresh", 10, main, &args)).unwrap();
        for inherit in [false, true] {
            std::fs::write(&lock, format!("free\n{record}")).unwrap();
            let held = std::fs::File::open(&lock).unwrap();
            held.try_lock()
                .map_err(|e| explain_lock_error(&lock, e.into()))
                .unwrap();
            let inode = held.metadata().unwrap();
            let stdout = if inherit {
                Stdio::from(held.try_clone().unwrap())
            } else {
                Stdio::null()
            };
            let mut child = Command::new("/bin/sh")
                .args(["-c", "read -r line || :"])
                .stdin(Stdio::piped())
                .stdout(stdout)
                .spawn()
                .unwrap();
            drop(held);
            let result = consume(&lock, "fresh", main, &args, || Ok(11)).map_err(|e| {
                if inherit {
                    e
                } else {
                    explain_lock_error(&lock, e)
                }
            });
            // wait closes the child's stdin before reaping it.
            let status = child.wait().unwrap();
            assert!(status.success());
            let named = lock.metadata().unwrap();
            assert_eq!((inode.dev(), inode.ino()), (named.dev(), named.ino()));
            eprintln!(
                "consume/try_lock dev={} ino={} child={} inherit={inherit}: {result:?}",
                inode.dev(),
                inode.ino(),
                child.id()
            );
            if inherit {
                assert!(matches!(
                    result.unwrap_err().downcast_ref::<std::fs::TryLockError>(),
                    Some(std::fs::TryLockError::WouldBlock)
                ));
                consume(&lock, "fresh", main, &args, || Ok(11))
                    .map_err(|e| explain_lock_error(&lock, e))
                    .unwrap();
            } else {
                result.unwrap();
            }
        }
    }

    #[test]
    fn worker_names_the_operation_and_exact_targets_to_the_verifier() {
        for operation in ["build-trim", "build-empty"] {
            let cmd = verifier(
                Path::new("main"),
                "lane",
                Path::new("base"),
                operation,
                &[PathBuf::from("target")],
            );
            assert_eq!(
                cmd.get_args().collect::<Vec<_>>(),
                [
                    "check-cleanup-request-scope",
                    "main",
                    "lane",
                    "base",
                    operation,
                    "target"
                ]
                .map(std::ffi::OsStr::new)
            );
        }
    }
}
