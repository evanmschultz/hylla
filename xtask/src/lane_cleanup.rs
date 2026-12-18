//! Only the declared lane cleanup policies are accepted. The same paths passed to the
//! guard are the paths consumed by the policy; no second command-line parser chooses them.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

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

// Only the account database supplies the home. Never use HOME or search PATH.
fn lane_program(
    home: Option<PathBuf>,
    uid: u32,
    metadata: impl Fn(&Path) -> std::io::Result<(u32, u32)>,
) -> Result<PathBuf> {
    let home = home
        .filter(|p| p.is_absolute())
        .ok_or_else(|| Refused("cannot find the real user's home folder".into()))?;
    let folder = home.join(".local/share/hylla-tools");
    let program = folder.join("lane");
    for (path, kind, expected) in [
        (&folder, libc::S_IFDIR, "folder"),
        (&program, libc::S_IFREG, "regular file"),
    ] {
        let (owner, mode) =
            metadata(path).map_err(|e| Refused(format!("cannot check {}: {e}", path.display())))?;
        if mode & u32::from(libc::S_IFMT) != u32::from(kind) {
            return Err(Refused(format!(
                "{} must be a {expected}, not a link or other type",
                path.display()
            ))
            .into());
        }
        if owner != uid || mode & 0o022 != 0 {
            return Err(Refused(format!(
                "{} must belong to the real user and not be writable by group or others",
                path.display()
            ))
            .into());
        }
        if mode & 0o100 == 0 {
            return Err(
                Refused(format!("{} needs owner execute permission", path.display())).into(),
            );
        }
    }
    Ok(program)
}

fn verifier(
    program: &Path,
    main: &Path,
    lane: &str,
    base: &Path,
    operation: &str,
    targets: &[PathBuf],
) -> std::process::Command {
    let mut verifier = std::process::Command::new(program);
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
        serde_json::from_str(record)
            .with_context(|| format!("invalid cleanup request JSON in {}", lock.display()))?;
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

fn cleanup_lock(
    claim: Result<std::fs::File>,
    policy: Policy<'_>,
    resource: &str,
    mut output: impl std::io::Write,
) -> Result<Option<std::fs::File>> {
    match claim {
        Err(e)
            if matches!(policy, Policy::Prune(_))
                && matches!(
                    e.downcast_ref::<std::fs::TryLockError>(),
                    Some(std::fs::TryLockError::WouldBlock)
                ) =>
        {
            writeln!(output, "prune skipped: the {resource} is busy")?;
            Ok(None)
        }
        other => other.map(Some),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Policy<'a> {
    Trim,
    Empty,
    /// May run on unlanded or dirty lanes: only day-old unused build output, never source.
    Prune(&'a Path),
}

/// The build tool checks the fresh mount's identity. Only its exact reported path qualifies.
fn fresh_volume(
    root: &Path,
    run: impl Fn(&mut std::process::Command) -> std::io::Result<std::process::Output>,
) -> Result<bool> {
    let out = run(std::process::Command::new("hylla-build").arg("fresh-root"))
        .context("run hylla-build fresh-root")?;
    anyhow::ensure!(
        out.status.success(),
        "hylla-build fresh-root failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let name = std::str::from_utf8(&out.stdout)?
        .strip_suffix('\n')
        .ok_or_else(|| anyhow::anyhow!("missing fresh-root path"))?;
    anyhow::ensure!(
        Path::new(name).is_absolute() && !name.contains('\n'),
        "invalid fresh-root path"
    );
    Ok(root.as_os_str() == Path::new(name).as_os_str())
}

#[derive(Debug)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

pub(crate) fn run(main: &Path, args: &[String]) -> Result<i32> {
    scoped_run(
        main,
        args,
        std::env::var_os("LANE_BUILD_VOLUME"),
        || {
            use std::os::unix::fs::MetadataExt as _;
            // SAFETY: getuid takes no arguments and accesses no caller memory.
            let uid = unsafe { libc::getuid() };
            lane_program(hylla_config::account_database_home(), uid, |path| {
                let meta = std::fs::symlink_metadata(path)?;
                Ok((meta.uid(), meta.mode()))
            })
        },
        |cmd| cmd.stdin(std::process::Stdio::null()).output(),
    )
}

fn scoped_run(
    main: &Path,
    args: &[String],
    volume: Option<std::ffi::OsString>,
    program: impl Fn() -> Result<PathBuf>,
    verify: impl Fn(&mut std::process::Command) -> std::io::Result<std::process::Output>,
) -> Result<i32> {
    exit_verdict(run_checked(main, args, volume, program, verify))
}

pub(super) fn exit_verdict(result: Result<i32>) -> Result<i32> {
    match result {
        Err(e) if e.is::<Refused>() => {
            eprintln!("lane-cleanup: {e}");
            Ok(build_empty::EXIT_REFUSED)
        }
        other => other,
    }
}

const VERSION_GAP: &str = "cleanup needs v2; install the lane tool 0.0.14 or newer and retry";

fn run_checked(
    main: &Path,
    args: &[String],
    volume: Option<std::ffi::OsString>,
    program: impl Fn() -> Result<PathBuf>,
    verify: impl Fn(&mut std::process::Command) -> std::io::Result<std::process::Output>,
) -> Result<i32> {
    let started = std::time::Instant::now();
    let malformed = || Refused("malformed cleanup request".into());
    let [lane, base, version, command, rest @ ..] = args else {
        return Err(malformed().into());
    };
    if matches!(
        version.as_str(),
        "build-trim" | "build-empty" | "object-prune"
    ) {
        return Err(Refused(VERSION_GAP.into()).into());
    }
    anyhow::ensure!(version == "v2", malformed());
    let (folders, policy) = match (command.as_str(), rest) {
        ("object-prune", [target]) if target == base => (rest, Policy::Prune(Path::new(lane))),
        ("build-trim", [_, delete]) if delete == "--delete" => (&rest[..1], Policy::Trim),
        ("build-empty", [paths @ .., delete, skip])
            if !paths.is_empty() && delete == "--delete" && skip == "--skip-busy" =>
        {
            (paths, Policy::Empty)
        }
        _ => return Err(malformed().into()),
    };
    let targets: Vec<_> = folders.iter().map(PathBuf::from).collect();
    use std::io::Read as _;
    let base = Path::new(base);
    let root = base.parent().ok_or_else(|| anyhow::anyhow!("no volume"))?;
    let fresh = volume.is_none() && !build_empty::ROOTS.iter().any(|p| Path::new(p) == root);
    let approved = match volume {
        Some(value) => Path::new(&value).is_absolute() && std::fs::canonicalize(value)? == root,
        None if fresh => fresh_volume(root, &verify)?,
        None => true,
    };
    anyhow::ensure!(approved, Refused("not an approved volume".into()));
    let checked_locks = || -> Result<(PathBuf, PathBuf)> {
        let mut check = verifier(&program()?, main, lane, base, command, &targets);
        let verdict = verify(&mut check).context("run lane check-cleanup-request-scope")?;
        if verdict.status.code() == Some(build_empty::EXIT_REFUSED) {
            return Err(Refused(format!(
                "lane check-cleanup-request-scope: {}",
                String::from_utf8_lossy(&verdict.stderr).trim()
            ))
            .into());
        }
        anyhow::ensure!(
            verdict.status.success(),
            "lane check-cleanup-request-scope failed: {}",
            String::from_utf8_lossy(&verdict.stderr).trim()
        );
        let (version, lane, guard): (String, PathBuf, PathBuf) =
            serde_json::from_slice(&verdict.stdout).map_err(|_| Refused(VERSION_GAP.into()))?;
        anyhow::ensure!(
            version == "v2" && lane.is_absolute() && guard.is_absolute(),
            Refused(VERSION_GAP.into())
        );
        Ok((lane, guard))
    };
    let (lock, guard) = checked_locks()?;
    check_single_build_root(
        Path::new(lane),
        base,
        std::env::var_os("CARGO_BUILD_BUILD_DIR").as_deref(),
    )?;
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
    let claim = consume(
        &lock,
        std::str::from_utf8(&hash.stdout)?.trim(),
        main,
        args,
        || {
            Ok(std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs())
        },
    );
    let Some(held_lane) = cleanup_lock(claim, policy, "lane", std::io::stdout())? else {
        return Ok(0);
    };
    with_reservation(held_lane, &guard, policy, |held_lane, held_guard| {
        guarded_policy_since(
            main,
            root,
            &targets,
            policy,
            started,
            std::io::stdout(),
            || {
                use std::os::unix::fs::MetadataExt as _;
                let (current_lock, current_guard) = checked_locks()?;
                if fresh && !matches!(policy, Policy::Prune(_)) {
                    check_fresh_targets(
                        root,
                        base,
                        Path::new(lane),
                        &targets,
                        policy,
                        std::fs::Metadata::dev,
                        || {
                            let out = verify(
                                std::process::Command::new("git").current_dir(main).args([
                                    "worktree",
                                    "list",
                                    "--porcelain",
                                    "-z",
                                ]),
                            )?;
                            anyhow::ensure!(out.status.success(), "git worktree list failed");
                            Ok(out.stdout)
                        },
                    )?;
                }
                verify_identity(held_lane, held_guard, &current_lock, &current_guard)
            },
        )
    })
}

fn verify_identity(
    git: &std::fs::File,
    reservation: &std::fs::File,
    lane: &Path,
    guard: &Path,
) -> Result<()> {
    use std::os::unix::fs::MetadataExt as _;
    for (file, path, what) in [
        (git, lane, "lane lock"),
        (reservation, guard, "build folder guard"),
    ] {
        let held = file.metadata()?;
        let named = std::fs::symlink_metadata(path)?;
        anyhow::ensure!(
            (named.dev(), named.ino()) == (held.dev(), held.ino()),
            "{what} changed"
        );
    }
    Ok(())
}

fn with_reservation(
    held_lane: std::fs::File,
    guard: &Path,
    policy: Policy<'_>,
    remove: impl FnOnce(&std::fs::File, &std::fs::File) -> Result<i32>,
) -> Result<i32> {
    use std::os::unix::fs::OpenOptionsExt as _;
    // The lane's release guard reserves the base and siblings against lane writers.
    // Cargo honors only the policy's profile locks, not this guard: a new profile can start.
    let file = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(guard)?;
    anyhow::ensure!(file.metadata()?.is_file(), "not a build folder guard");
    let claim = match file.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) if !matches!(policy, Policy::Prune(_)) => {
            return Err(Refused(
                "another cleanup or a release holds this lane's build folder; retry when it ends"
                    .into(),
            )
            .into());
        }
        result => result.map(|()| file).map_err(Into::into),
    };
    let Some(reservation) = cleanup_lock(claim, policy, "build folder", std::io::stdout())? else {
        return Ok(0);
    };
    // A timed-out release can leave a live child even after dropping the guard.
    // Match lane's writable check under the reservation, before giving git back.
    for suffix in ["tmp", "out", "err", ""] {
        let path = guard.with_extension(suffix);
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
            Ok(_) => return Err(Refused(format!("release pending: {}", path.display())).into()),
        }
    }
    held_lane.unlock()?;
    remove(&held_lane, &reservation)
}

#[cfg(test)]
pub(super) fn guarded_policy(
    main: &Path,
    root: &Path,
    targets: &[PathBuf],
    policy: Policy,
    verify: impl FnOnce() -> Result<()>,
) -> Result<i32> {
    guarded_policy_since(
        main,
        root,
        targets,
        policy,
        std::time::Instant::now(),
        std::io::stdout(),
        verify,
    )
}

fn guarded_policy_since(
    main: &Path,
    root: &Path,
    targets: &[PathBuf],
    policy: Policy,
    started: std::time::Instant,
    output: impl std::io::Write,
    verify: impl FnOnce() -> Result<()>,
) -> Result<i32> {
    let Some(_volume) = cleanup_lock(hold_volume(root), policy, "volume", output)? else {
        return Ok(0);
    };
    verify()?;
    match policy {
        Policy::Empty => return build_empty::scoped(root, targets),
        Policy::Trim => match Lsof.check(&targets[0]) {
            Open::Clear => build_trim::scoped(main, &targets[0])?,
            Open::Some(who) => bail!("a process has a file open in it: {who}"),
            Open::Unknown(why) => bail!("lsof could not tell: {why}"),
        },
        Policy::Prune(lane) => {
            let base = &targets[0];
            match check_prune_base(root, base, lane)? {
                Some(reason) => println!("object files: skipped: {reason}"),
                None => prune_verified_base(base, &started)?,
            }
        }
    }
    Ok(0)
}

/// Cleanup locks only the verified base; it never follows a configured intermediate root.
/// This checks the environment and lane-local files below, not ancestor or Cargo home config
/// files or additional includes. A relative setting is refused rather than resolved for deletion.
fn check_single_build_root(
    lane: &Path,
    base: &Path,
    env_build_dir: Option<&std::ffi::OsStr>,
) -> Result<()> {
    if let Some(dir) = env_build_dir {
        anyhow::ensure!(
            Path::new(dir) == base,
            Refused("CARGO_BUILD_BUILD_DIR must be the verified build folder".into())
        );
    }
    for relative in [
        ".cargo/config",
        ".cargo/config.toml",
        ".hylla/cargo-build.toml",
    ] {
        let path = lane.join(relative);
        let Some(config) = read_build_config(&path)? else {
            continue;
        };
        if let Some(value) = config.get("build").and_then(|build| build.get("build-dir")) {
            anyhow::ensure!(
                value.as_str().is_some_and(|s| Path::new(s) == base),
                Refused(format!(
                    "{}: build-dir must be the verified build folder",
                    path.display()
                ))
            );
        }
    }
    Ok(())
}

fn read_build_config(path: &Path) -> Result<Option<toml::Table>> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let file = match std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        other => other.with_context(|| format!("read {}", path.display()))?,
    };
    anyhow::ensure!(
        file.metadata()?.is_file(),
        "not a config file: {}",
        path.display()
    );
    let mut text = String::new();
    file.take(65537).read_to_string(&mut text)?;
    anyhow::ensure!(text.len() <= 65536, "oversized config: {}", path.display());
    let config: toml::Table =
        toml::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
    Ok(Some(config))
}

/// Only trim may derive sibling ownership from the registered base.
fn check_fresh_targets(
    root: &Path,
    base: &Path,
    lane: &Path,
    targets: &[PathBuf],
    policy: Policy,
    device: impl Fn(&std::fs::Metadata) -> u64,
    worktrees: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<()> {
    let wrong = || Refused("fresh-volume cleanup requires the marked base target".into());
    let [target] = targets else {
        return Err(wrong().into());
    };
    let sibling = target.as_os_str() != base.as_os_str();
    if sibling {
        anyhow::ensure!(
            matches!(policy, Policy::Trim)
                && ["-tauri", "-mobile"].iter().any(|suffix| {
                    let mut expected = base.as_os_str().to_owned();
                    expected.push(suffix);
                    target.as_os_str() == expected
                }),
            wrong()
        );
    }
    if let Some(reason) = check_prune_base(root, base, lane)? {
        return Err(Refused(reason.into()).into());
    }
    if !sibling {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(target)
        .map_err(|e| Refused(format!("cannot inspect sibling directory: {e}")))?;
    anyhow::ensure!(
        meta.is_dir(),
        Refused("sibling is not a real directory".into())
    );
    anyhow::ensure!(
        device(&meta) == device(&std::fs::symlink_metadata(base)?),
        Refused("sibling is on a different device from the base".into())
    );
    let marker = target.join(build_empty::OWNER_MARKER);
    match std::fs::symlink_metadata(&marker) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Ok(m) if m.is_file() => {
            check_owner(&marker, lane).map_err(|e| Refused(format!("{e:#}")))?
        }
        Ok(_) => return Err(Refused("not an owner marker file".into()).into()),
        Err(e) => return Err(Refused(format!("cannot inspect sibling owner marker: {e}")).into()),
    }
    let listing = worktrees().map_err(|e| Refused(format!("cannot list worktree claims: {e}")))?;
    check_sibling_claims(&listing, lane, target, &meta)
}

fn check_sibling_claims(
    listing: &[u8],
    lane: &Path,
    target: &Path,
    meta: &std::fs::Metadata,
) -> Result<()> {
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::MetadataExt as _;
    let mut found_lane = false;
    for path in listing
        .split(|b| *b == 0)
        .filter_map(|field| field.strip_prefix(b"worktree "))
    {
        let other = Path::new(std::ffi::OsStr::from_bytes(path));
        anyhow::ensure!(other.is_absolute(), Refused("invalid worktree path".into()));
        if other == lane {
            found_lane = true;
            continue;
        }
        let claimed = || Refused("another worktree claims the sibling build folder".into());
        if let Some(name) = other.file_name().and_then(|s| s.to_str()) {
            anyhow::ensure!(
                target.file_name()
                    != Some(std::ffi::OsStr::new(&format!(
                        "hylla-build-{}",
                        name.to_ascii_lowercase()
                    ))),
                claimed()
            );
        }
        let path = other.join(".hylla/cargo-build.toml");
        let Some(config) = read_build_config(&path)
            .map_err(|e| Refused(format!("cannot check saved target: {e:#}")))?
        else {
            continue;
        };
        if let Some(value) = config.get("build").and_then(|b| b.get("target-dir")) {
            let dir = value
                .as_str()
                .ok_or_else(|| Refused("invalid saved target-dir".into()))?;
            let saved = other.join(dir);
            anyhow::ensure!(saved != target, claimed());
            // Resolve aliases only for comparison, never as cleanup targets.
            match std::fs::metadata(&saved) {
                Ok(m) => anyhow::ensure!((m.dev(), m.ino()) != (meta.dev(), meta.ino()), claimed()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => {
                    return Err(Refused(format!("cannot inspect saved target-dir: {e}")).into());
                }
            }
        }
    }
    anyhow::ensure!(
        found_lane,
        Refused("lane missing from worktree list".into())
    );
    Ok(())
}

/// Only the lane's marked base folder qualifies; its unmarked mobile and Tauri siblings do not.
fn check_prune_base(root: &Path, base: &Path, lane: &Path) -> Result<Option<&'static str>> {
    let name = lane
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Refused("no lane name".into()))?;
    anyhow::ensure!(
        lane.is_absolute()
            && name.starts_with("wt-")
            && base.as_os_str()
                == root
                    .join(format!("hylla-build-{}", name.to_ascii_lowercase()))
                    .as_os_str(),
        Refused("not the lane's base build folder".into())
    );
    let metadata = |path: &Path| match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(anyhow::Error::new(Refused(
            format!("missing {}", path.display()),
        ))),
        result => result.map_err(anyhow::Error::from),
    };
    anyhow::ensure!(
        !lane
            .components()
            .any(|part| part == std::path::Component::ParentDir)
            && lane.components().collect::<PathBuf>().as_os_str() == lane.as_os_str(),
        Refused("lane path is not canonical".into())
    );
    match std::fs::symlink_metadata(base) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Some("no registered build folder on disk"));
        }
        result => anyhow::ensure!(result?.is_dir(), Refused("not a base directory".into())),
    }
    let real = std::fs::canonicalize(base)?;
    anyhow::ensure!(
        real.as_os_str() == base.as_os_str() && real.parent() != Some(Path::new("/Volumes")),
        Refused("not a canonical base build folder".into())
    );
    let owner_path = base.join(build_empty::OWNER_MARKER);
    anyhow::ensure!(
        metadata(&owner_path)?.is_file(),
        Refused("not an owner marker file".into())
    );
    check_owner(&owner_path, lane)?;
    match std::fs::symlink_metadata(base.join(build_trim::BUILD_FOLDER_MARK)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Some("no Cargo build marker")),
        result => {
            anyhow::ensure!(
                result?.is_file(),
                Refused("not a marked cargo build folder".into())
            );
            Ok(None)
        }
    }
}

fn check_owner(owner_path: &Path, lane: &Path) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Owner {
        worktree: PathBuf,
    }
    let marker = std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(owner_path)?;
    anyhow::ensure!(marker.metadata()?.is_file(), "not an owner marker file");
    let owner: Owner = serde_json::from_reader(marker)
        .with_context(|| format!("invalid owner marker JSON in {}", owner_path.display()))?;
    anyhow::ensure!(
        owner.worktree.as_os_str() == lane.as_os_str(),
        Refused("build folder belongs to another lane".into())
    );
    Ok(())
}

/// A write anywhere in the profile protects it. Directory timestamps and the three
/// top-level locks are not build output; taking a missing lock creates its file.
fn newest_profile_write(
    profile: &Path,
    checkpoint: impl Fn() -> Result<()>,
) -> Result<Option<std::time::SystemTime>> {
    let mut newest = None;
    let mut dirs = vec![profile.to_owned()];
    while let Some(dir) = dirs.pop() {
        checkpoint()?;
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            checkpoint()?;
            if dir == profile
                && crate::object_prune::LOCK_FILES
                    .iter()
                    .any(|name| entry.file_name() == std::ffi::OsStr::new(name))
            {
                continue;
            }
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                dirs.push(path);
            } else if meta.is_file() {
                newest = newest.max(Some(meta.modified()?));
            }
        }
    }
    Ok(newest)
}

/// Cross builds use host artifacts but take locks and write output in `<target>/debug`.
/// Discover their real profile folders without following a top-level symlink.
fn debug_profiles(base: &Path, checkpoint: impl Fn() -> Result<()>) -> Result<Vec<PathBuf>> {
    let mut profiles = vec![base.join("debug")];
    for entry in std::fs::read_dir(base)? {
        let entry = entry?;
        checkpoint()?;
        if entry.file_name() == "debug" || !entry.file_type()?.is_dir() {
            continue;
        }
        let candidate = entry.path().join("debug");
        match std::fs::symlink_metadata(&candidate) {
            Ok(m) if m.is_dir() => profiles.push(candidate),
            Ok(_) => bail!("{} is not a real debug directory", candidate.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    profiles.sort();
    Ok(profiles)
}

/// Removes stale units from `debug/{.fingerprint,build,deps}` only after 24 hours without
/// a write to build output in any host or cross debug profile. Even the lane's
/// entire compiled set can qualify; its next build uses the compile cache and rebuilds misses.
/// An incomplete scan or removal must not be reported as success.
fn prune_verified_base(base: &Path, started: &std::time::Instant) -> Result<()> {
    scoped_prune_timed(
        base,
        |folder, locked, left| Lsof.scoped_check(folder, locked, left),
        started,
        std::io::stdout(),
    )
}

const PRUNE_BOUND: std::time::Duration = std::time::Duration::from_secs(45);

trait Elapsed {
    fn elapsed(&self) -> std::time::Duration;
}

impl Elapsed for std::time::Instant {
    fn elapsed(&self) -> std::time::Duration {
        std::time::Instant::elapsed(self)
    }
}

#[cfg(test)]
fn prune_with_open_check(base: &Path, check: impl FnMut(&Path, bool) -> Open) -> Result<()> {
    scoped_prune(base, check, &std::time::Instant::now(), std::io::stdout())
}

#[derive(Debug)]
struct TimeBound;

impl std::fmt::Display for TimeBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("prune skipped: time bound reached")
    }
}
impl std::error::Error for TimeBound {}

#[cfg(test)]
fn scoped_prune(
    base: &Path,
    mut check: impl FnMut(&Path, bool) -> Open,
    clock: &impl Elapsed,
    output: impl std::io::Write,
) -> Result<()> {
    scoped_prune_timed(
        base,
        |folder, locked, _| check(folder, locked),
        clock,
        output,
    )
}

fn scoped_prune_timed(
    base: &Path,
    mut probe: impl FnMut(&Path, bool, std::time::Duration) -> Open,
    clock: &impl Elapsed,
    mut output: impl std::io::Write,
) -> Result<()> {
    let remaining = || {
        let left = PRUNE_BOUND.saturating_sub(clock.elapsed());
        anyhow::ensure!(!left.is_zero(), TimeBound);
        Ok(left)
    };
    let checkpoint = || remaining().map(|_| ());
    let check = |folder: &Path, locked| -> Result<Open> {
        let verdict = probe(folder, locked, remaining()?);
        checkpoint()?;
        Ok(verdict)
    };
    match prune_before_deadline(base, check, checkpoint, &mut output) {
        Err(e) if e.is::<TimeBound>() => Ok(writeln!(output, "{TimeBound}")?),
        result => result,
    }
}

fn prune_before_deadline(
    base: &Path,
    mut check: impl FnMut(&Path, bool) -> Result<Open>,
    checkpoint: impl Fn() -> Result<()>,
    output: &mut impl std::io::Write,
) -> Result<()> {
    use crate::object_prune::{
        delete_units, hold_cargo_locks, plan_with_fingerprint_reads, prune_lines,
    };
    use std::time::{Duration, SystemTime};

    let profile = base.join("debug");
    match std::fs::symlink_metadata(&profile) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("object files: skipped: no debug profile");
            return Ok(());
        }
        Err(e) => return Err(e.into()),
        Ok(meta) => anyhow::ensure!(meta.is_dir(), "debug profile is not a directory"),
    }
    let mut clear = |locked| -> Result<bool> {
        match check(base, locked)? {
            Open::Clear => Ok(true),
            Open::Some(who) => {
                println!("object files: skipped: files open ({who})");
                Ok(false)
            }
            Open::Unknown(why) => bail!("lsof could not tell: {why}"),
        }
    };
    if !clear(false)? {
        return Ok(());
    }
    let profiles = debug_profiles(base, &checkpoint)?;
    let mut held = Vec::new();
    for dir in &profiles {
        checkpoint()?;
        match hold_cargo_locks(dir, true) {
            Ok(locks) => held.extend(locks),
            Err(e) if e.is::<crate::object_prune::LockHeld>() => {
                println!("object files: skipped: {e}");
                return Ok(());
            }
            Err(e) => return Err(e),
        }
    }
    let now = SystemTime::now();
    let limit = Duration::from_secs(24 * 3600);
    let plan = plan_with_fingerprint_reads(&profile, limit, now, false, &checkpoint)?;
    for skipped in &plan.skipped {
        println!("object files: skipped symlink {}", skipped.display());
    }
    for missing in &plan.missing {
        println!("object files: no {missing} folder");
    }
    if let Some(error) = plan.errors.first() {
        bail!("incomplete prune scan; nothing removed: {error}");
    }
    if let Some(warning) = plan.unrecognized_output_warning() {
        writeln!(output, "{warning} ({})", profile.display())?;
    }
    let mut newest = None;
    for dir in &profiles {
        newest = newest.max(newest_profile_write(dir, &checkpoint)?);
    }
    if let Some(newest) = newest {
        let age = now.duration_since(newest).unwrap_or_default();
        if age < limit {
            println!(
                "object files: skipped: in use: newest write {} seconds ago",
                age.as_secs()
            );
            return Ok(());
        }
    }
    // A runner may open an artifact during planning without holding a Cargo lock.
    // This narrows that window; it cannot exclude an opener after the check.
    if debug_profiles(base, &checkpoint)? != profiles {
        println!("object files: skipped: debug profiles changed during planning");
        return Ok(());
    }
    if !clear(true)? {
        return Ok(());
    }
    // Check between units, never between a fingerprint and the rest of its outputs.
    let mut expired = None;
    let removed = delete_units(plan.stale().take_while(|_| {
        expired = checkpoint().err();
        expired.is_none()
    }));
    if let Some(error) = removed.errors.first() {
        bail!(
            "prune incomplete: {} units removed, {} failed: {error}",
            removed.removed,
            removed.failed.len()
        );
    }
    drop(held);
    if expired.is_none() || removed.removed > 0 {
        for line in prune_lines(&removed) {
            writeln!(output, "{line}")?;
        }
    }
    expired.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadline_finishes_one_unit_then_releases_locks_for_the_next_run() {
        use std::time::{Duration, SystemTime};
        struct Clock(PathBuf);
        impl Elapsed for Clock {
            fn elapsed(&self) -> Duration {
                Duration::from_secs(if self.0.exists() { 44 } else { 45 })
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("debug");
        let deps = profile.join("deps");
        std::fs::create_dir_all(&deps).unwrap();
        let old = SystemTime::now() - Duration::from_secs(30 * 3600);
        let unit = |hash, ext| deps.join(format!("libtest-{hash:016x}.{ext}"));
        for hash in [1, 2] {
            for ext in ["rlib", "rmeta"] {
                std::fs::File::create(unit(hash, ext))
                    .unwrap()
                    .set_times(
                        std::fs::FileTimes::new()
                            .set_modified(old)
                            .set_accessed(old),
                    )
                    .unwrap();
            }
        }
        let mut output = Vec::new();
        scoped_prune(
            tmp.path(),
            |_, locked| {
                if locked {
                    let build = std::fs::File::open(profile.join(".cargo-build-lock")).unwrap();
                    assert!(matches!(
                        build.try_lock(),
                        Err(std::fs::TryLockError::WouldBlock)
                    ));
                }
                Open::Clear
            },
            &Clock(unit(1, "rlib")),
            &mut output,
        )
        .unwrap();
        assert_eq!(
            output,
            b"object files: removed 1 units, 0.0 GiB\nprune skipped: time bound reached\n"
        );
        for ext in ["rlib", "rmeta"] {
            assert!(!unit(1, ext).exists());
            assert!(unit(2, ext).exists());
        }
        drop(crate::object_prune::hold_cargo_locks(&profile, true).unwrap());
        output.clear();
        scoped_prune(
            tmp.path(),
            |_, _| Open::Clear,
            &Clock(unit(2, "rlib")),
            &mut output,
        )
        .unwrap();
        assert_eq!(output, b"object files: removed 1 units, 0.0 GiB\n");
        for ext in ["rlib", "rmeta"] {
            assert!(!unit(2, ext).exists());
        }
    }

    #[test]
    fn expired_clock_stops_planning_before_taking_cargo_locks() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("debug");
        std::fs::create_dir(&profile).unwrap();
        let started = std::time::Instant::now() - std::time::Duration::from_secs(46);
        let mut output = Vec::new();
        scoped_prune(tmp.path(), |_, _| Open::Clear, &started, &mut output).unwrap();
        assert_eq!(output, b"prune skipped: time bound reached\n");
        assert!(!profile.join(".cargo-lock").exists());
    }

    #[test]
    fn both_lsof_probes_get_the_remaining_worker_time_and_skip_if_it_runs_out() {
        use std::cell::Cell;
        use std::time::Duration;
        struct Clock(Cell<u64>);
        impl Elapsed for Clock {
            fn elapsed(&self) -> Duration {
                Duration::from_secs(self.0.get())
            }
        }
        for expire_while_locked in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            for folder in ["debug/deps", "debug/build", "debug/.fingerprint"] {
                std::fs::create_dir_all(tmp.path().join(folder)).unwrap();
            }
            let artifact = tmp.path().join("debug/deps/libtest-0000000000000001.rlib");
            let old = std::time::SystemTime::now() - Duration::from_secs(48 * 3600);
            std::fs::File::create(&artifact)
                .unwrap()
                .set_times(
                    std::fs::FileTimes::new()
                        .set_modified(old)
                        .set_accessed(old),
                )
                .unwrap();
            let clock = Clock(Cell::new(17));
            let mut calls = Vec::new();
            let mut output = Vec::new();
            scoped_prune_timed(
                tmp.path(),
                |_, locked, left| {
                    calls.push((locked, left.as_secs()));
                    if locked == expire_while_locked {
                        clock.0.set(45);
                        Open::Some("late result".into())
                    } else {
                        clock.0.set(42);
                        Open::Clear
                    }
                },
                &clock,
                &mut output,
            )
            .unwrap();
            let expected = [(false, 28), (true, 3)];
            assert_eq!(calls, &expected[..if expire_while_locked { 2 } else { 1 }]);
            assert_eq!(output, b"prune skipped: time bound reached\n");
            assert!(artifact.is_file());
        }
    }

    #[test]
    fn unknown_open_files_fail_without_a_deadline_skip() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("debug")).unwrap();
        let mut output = Vec::new();
        let err = scoped_prune(
            tmp.path(),
            |_, _| Open::Unknown("probe failed".into()),
            &std::time::Instant::now(),
            &mut output,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "lsof could not tell: probe failed");
        assert!(output.is_empty());
    }

    #[test]
    fn recent_cross_profile_write_protects_an_old_host_unit() {
        use std::time::{Duration, SystemTime};
        let tmp = tempfile::tempdir().unwrap();
        let deps = tmp.path().join("debug/deps");
        let cross = tmp.path().join("cross/debug");
        std::fs::create_dir_all(&deps).unwrap();
        std::fs::create_dir_all(&cross).unwrap();
        let lib = deps.join("libtest-0000000000000001.rlib");
        for (path, age) in [(&lib, 48), (&cross.join("output"), 12)] {
            let time = SystemTime::now() - Duration::from_secs(age * 3600);
            std::fs::File::create(path)
                .unwrap()
                .set_times(
                    std::fs::FileTimes::new()
                        .set_modified(time)
                        .set_accessed(time),
                )
                .unwrap();
        }
        prune_with_open_check(tmp.path(), |_, _| Open::Clear).unwrap();
        assert!(lib.exists());
    }

    #[test]
    fn a_file_opened_after_planning_protects_the_stale_unit() {
        let tmp = tempfile::tempdir().unwrap();
        let deps = tmp.path().join("debug/deps");
        std::fs::create_dir_all(&deps).unwrap();
        let lib = deps.join("libexample-0123456789abcdef.rlib");
        let file = std::fs::File::create(&lib).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 3600);
        file.set_times(
            std::fs::FileTimes::new()
                .set_modified(old)
                .set_accessed(old),
        )
        .unwrap();
        drop(file);
        prune_with_open_check(tmp.path(), |base, _| {
            if base.join("debug/.cargo-lock").exists() {
                Open::Some("test runner".into())
            } else {
                Open::Clear
            }
        })
        .unwrap();
        assert!(lib.exists(), "late-open library was deleted");
    }

    // One process per test: a sibling thread's child can inherit the locked descriptor.
    #[test]
    fn scoped_prune_refuses_an_unmarked_base_even_without_output() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let base = root.join("hylla-build-wt-unmarked");
        std::fs::create_dir(&base).unwrap();
        std::fs::write(base.join(build_trim::BUILD_FOLDER_MARK), "{}").unwrap();
        let result = guarded_policy(
            &root,
            &root,
            &[base],
            Policy::Prune(Path::new("/wt-unmarked")),
            || Ok(()),
        );
        assert!(
            result.is_err(),
            "an unmarked folder must be refused: {result:?}"
        );
    }

    #[test]
    fn theseus_prune_reaches_scope_check_and_preserves_its_verdict() {
        use std::os::unix::process::ExitStatusExt as _;
        let base = "/Volumes/Theseus/hylla-build-wt-example";
        let args = ["/wt-example", base, "v2", "object-prune", base].map(str::to_owned);
        for status in [77, 1] {
            let called = std::cell::Cell::new(false);
            let result = scoped_run(Path::new("/fixture"), &args, None, fixture_program, |cmd| {
                if cmd.get_program() == "hylla-build" {
                    return Ok(std::process::Output {
                        status: std::process::ExitStatus::from_raw(0),
                        stdout: b"/Volumes/Theseus\n".to_vec(),
                        stderr: vec![],
                    });
                }
                called.set(true);
                Ok(std::process::Output {
                    status: std::process::ExitStatus::from_raw(status << 8),
                    stdout: vec![],
                    stderr: b"scope check".to_vec(),
                })
            });
            assert!(called.get());
            if status == 77 {
                assert_eq!(result.unwrap(), 77);
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[test]
    fn a_symlinked_cargo_config_is_not_treated_as_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("target");
        let config = tmp.path().join(".cargo/config.toml");
        let valid = tmp.path().join("valid.toml");
        std::fs::create_dir(tmp.path().join(".cargo")).unwrap();
        std::fs::write(&valid, "").unwrap();
        std::os::unix::fs::symlink(valid, &config).unwrap();
        let err = check_single_build_root(tmp.path(), &base, None).unwrap_err();
        assert!(
            err.to_string().contains(config.to_str().unwrap()),
            "{err:#}"
        );
        assert_eq!(
            err.downcast_ref::<std::io::Error>()
                .and_then(|e| e.raw_os_error()),
            Some(libc::ELOOP)
        );
    }

    #[test]
    fn separate_build_directory_in_the_environment_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("target");
        check_single_build_root(t.path(), &base, Some(base.as_os_str())).unwrap();
        let other = t.path().join("elsewhere");
        let err = check_single_build_root(t.path(), &base, Some(other.as_os_str())).unwrap_err();
        assert!(
            err.is::<Refused>() && err.to_string().contains("CARGO_BUILD_BUILD_DIR"),
            "{err}"
        );
        assert!(!other.exists());
    }

    #[test]
    fn scoped_worker_refuses_a_separate_lane_build_directory() {
        use std::os::unix::process::ExitStatusExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let lane = root.join("wt-example");
        let base = root.join("hylla-build-wt-example");
        std::fs::create_dir_all(lane.join(".hylla")).unwrap();
        std::fs::write(
            lane.join(".hylla/cargo-build.toml"),
            "[build]\nbuild-dir = 'separate'\n",
        )
        .unwrap();
        let args = [
            lane.to_str().unwrap(),
            base.to_str().unwrap(),
            "v2",
            "object-prune",
            base.to_str().unwrap(),
        ]
        .map(str::to_owned);
        let verdict = run_checked(
            &root,
            &args,
            Some(root.clone().into_os_string()),
            fixture_program,
            |_| {
                Ok(std::process::Output {
                    status: std::process::ExitStatus::from_raw(0),
                    stdout: br#"["v2","/checked-lock","/guard"]"#.to_vec(),
                    stderr: vec![],
                })
            },
        );
        let err = verdict.unwrap_err();
        assert!(
            err.is::<Refused>() && err.to_string().contains("build-dir"),
            "{err:#}"
        );
    }

    #[test]
    fn all_scoped_policies_consider_the_verified_fresh_volume() {
        use std::os::unix::process::ExitStatusExt as _;
        for root in ["/Volumes/Theseus", "/Volumes/other"] {
            let base = format!("{root}/hylla-build-wt-test");
            for tail in [
                vec!["build-trim", &base, "--delete"],
                vec!["build-empty", &base, "--delete", "--skip-busy"],
                vec!["object-prune", &base],
            ] {
                let args = ["/wt-test", &base, "v2"]
                    .into_iter()
                    .chain(tail)
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                let verdict =
                    scoped_run(Path::new("/fixture"), &args, None, fixture_program, |cmd| {
                        if cmd.get_program() == "hylla-build" {
                            assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["fresh-root"]);
                            Ok(std::process::Output {
                                status: std::process::ExitStatus::from_raw(0),
                                stdout: b"/Volumes/Theseus\n".to_vec(),
                                stderr: vec![],
                            })
                        } else {
                            Err(std::io::Error::other("reached installed verifier"))
                        }
                    });
                if root == "/Volumes/Theseus" {
                    assert_eq!(
                        format!("{:#}", verdict.unwrap_err()),
                        "run lane check-cleanup-request-scope: reached installed verifier"
                    );
                } else {
                    assert_eq!(verdict.unwrap(), 77);
                }
            }
        }
    }

    #[test]
    fn fresh_trim_refuses_a_different_device_or_independent_claim() {
        use std::os::unix::fs::MetadataExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let base = root.join("hylla-build-wt-test");
        let sibling = root.join("hylla-build-wt-test-mobile");
        let other = root.join("wt-unrelated");
        std::fs::create_dir(&base).unwrap();
        std::fs::create_dir(&sibling).unwrap();
        std::fs::write(base.join(build_trim::BUILD_FOLDER_MARK), "{}").unwrap();
        std::fs::write(
            base.join(build_empty::OWNER_MARKER),
            r#"{"worktree":"/wt-test"}"#,
        )
        .unwrap();
        let check = |policy, device: &dyn Fn(&std::fs::Metadata) -> u64| {
            let err = check_fresh_targets(
                &root,
                &base,
                Path::new("/wt-test"),
                std::slice::from_ref(&sibling),
                policy,
                device,
                || {
                    Ok(
                        format!("worktree /wt-test\0\0worktree {}\0\0", other.display())
                            .into_bytes(),
                    )
                },
            )
            .unwrap_err();
            assert!(err.is::<Refused>(), "{err:#}");
            err.to_string()
        };
        let ino = sibling.metadata().unwrap().ino();
        assert_eq!(
            check(Policy::Trim, &|m| u64::from(m.ino() == ino)),
            "sibling is on a different device from the base"
        );
        std::fs::create_dir_all(other.join(".hylla")).unwrap();
        std::fs::write(
            other.join(".hylla/cargo-build.toml"),
            format!("[build]\ntarget-dir = '{}'\n", sibling.display()),
        )
        .unwrap();
        assert_eq!(
            check(Policy::Trim, &std::fs::Metadata::dev),
            "another worktree claims the sibling build folder"
        );
        std::os::unix::fs::symlink(&sibling, other.join("alias")).unwrap();
        std::fs::write(
            other.join(".hylla/cargo-build.toml"),
            "[build]\ntarget-dir = 'alias'\n",
        )
        .unwrap();
        assert_eq!(
            check(Policy::Trim, &std::fs::Metadata::dev),
            "another worktree claims the sibling build folder"
        );
    }

    #[test]
    fn only_trim_accepts_a_sibling_with_a_clear_worktree_listing() {
        use std::os::unix::fs::MetadataExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let base = root.join("hylla-build-wt-test");
        let sibling = root.join("hylla-build-wt-test-tauri");
        std::fs::create_dir(&base).unwrap();
        std::fs::create_dir(&sibling).unwrap();
        std::fs::write(base.join(build_trim::BUILD_FOLDER_MARK), "{}").unwrap();
        std::fs::write(
            base.join(build_empty::OWNER_MARKER),
            r#"{"worktree":"/wt-test"}"#,
        )
        .unwrap();
        let check = |policy, listing| {
            check_fresh_targets(
                &root,
                &base,
                Path::new("/wt-test"),
                std::slice::from_ref(&sibling),
                policy,
                std::fs::Metadata::dev,
                || listing,
            )
        };
        let clear = b"worktree /wt-test\0\0";
        for (policy, listing, reason) in [
            (
                Policy::Trim,
                Ok(b"worktree /wt-test\0\0worktree /wt-test-tauri\0\0".to_vec()),
                "another worktree claims the sibling build folder",
            ),
            (
                Policy::Trim,
                Ok(format!("worktree {}\0\0", root.display()).into_bytes()),
                "lane missing from worktree list",
            ),
            (
                Policy::Trim,
                Err(anyhow::anyhow!("list failed")),
                "cannot list worktree claims: list failed",
            ),
            (
                Policy::Empty,
                Ok(clear.to_vec()),
                "fresh-volume cleanup requires the marked base target",
            ),
        ] {
            let err = check(policy, listing).unwrap_err();
            assert!(err.is::<Refused>(), "{err:#}");
            assert_eq!(err.to_string(), reason);
        }
        check(Policy::Trim, Ok(clear.to_vec())).unwrap();
    }

    #[test]
    fn fresh_trim_checks_the_base_before_accepting_exact_siblings() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let base = root.join("hylla-build-wt-test");
        let tauri = root.join("hylla-build-wt-test-tauri");
        let mobile = root.join("hylla-build-wt-test-mobile");
        use std::os::unix::fs::MetadataExt as _;
        let check = |targets: &[PathBuf]| {
            check_fresh_targets(
                &root,
                &base,
                Path::new("/wt-test"),
                targets,
                Policy::Trim,
                std::fs::Metadata::dev,
                || Ok(b"worktree /wt-test\0HEAD abc\0\0".to_vec()),
            )
        };
        let refused = |targets: &[PathBuf], reason: &str| {
            let err = check(targets).unwrap_err();
            assert!(err.is::<Refused>(), "{err:#}");
            assert_eq!(err.to_string(), reason);
        };
        std::fs::create_dir(&tauri).unwrap();
        let target = std::slice::from_ref(&tauri);
        refused(target, "no registered build folder on disk");
        std::fs::create_dir(&base).unwrap();
        std::fs::write(base.join(build_trim::BUILD_FOLDER_MARK), "{}").unwrap();
        let owner = base.join(build_empty::OWNER_MARKER);
        std::fs::write(&owner, r#"{"worktree":"/wt-other"}"#).unwrap();
        refused(target, "build folder belongs to another lane");
        std::fs::write(&owner, r#"{"worktree":"/wt-test"}"#).unwrap();
        let wrong = "fresh-volume cleanup requires the marked base target";
        for name in [
            "hylla-build-wt-test-tauri-x",
            "hylla-build-wt-test-TAURI",
            "hylla-build-wt-test-tauri/",
            "hylla-build-wt-test-other",
            "sub/hylla-build-wt-test-mobile",
        ] {
            refused(&[root.join(name)], wrong);
        }
        refused(&[base.clone(), tauri.clone()], wrong);
        std::os::unix::fs::symlink(&tauri, &mobile).unwrap();
        refused(
            std::slice::from_ref(&mobile),
            "sibling is not a real directory",
        );
        std::fs::remove_file(&mobile).unwrap();
        std::fs::create_dir(&mobile).unwrap();
        let marker = mobile.join(build_empty::OWNER_MARKER);
        std::fs::write(&marker, r#"{"worktree":"/wt-other"}"#).unwrap();
        refused(
            std::slice::from_ref(&mobile),
            "build folder belongs to another lane",
        );
        std::fs::remove_file(&marker).unwrap();
        std::os::unix::fs::symlink(&owner, &marker).unwrap();
        refused(std::slice::from_ref(&mobile), "not an owner marker file");
        std::fs::remove_file(marker).unwrap();
        check(target).unwrap();
        check(&[mobile]).unwrap();
        std::fs::write(
            tauri.join(build_empty::OWNER_MARKER),
            r#"{"worktree":"/wt-test"}"#,
        )
        .unwrap();
        check(target).unwrap();
    }

    #[test]
    fn fresh_volume_requires_the_lane_owner_before_cleanup() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let base = root.join("hylla-build-wt-test");
        std::fs::create_dir(&base).unwrap();
        std::fs::write(base.join(build_trim::BUILD_FOLDER_MARK), "{}").unwrap();
        let check = || {
            check_fresh_targets(
                &root,
                &base,
                Path::new("/wt-test"),
                std::slice::from_ref(&base),
                Policy::Empty,
                |_| unreachable!(),
                || unreachable!(),
            )
        };
        assert_eq!(exit_verdict(check().map(|_| 0)).unwrap(), 77);
        assert!(base.join(build_trim::BUILD_FOLDER_MARK).is_file());
        std::fs::write(
            base.join(build_empty::OWNER_MARKER),
            r#"{"worktree":"/wt-test"}"#,
        )
        .unwrap();
        check().unwrap();
    }

    #[test]
    fn swapped_identity_after_handoff_never_reaches_removal() {
        for (name, expected) in [
            ("lane.lock", "lane lock changed"),
            ("lane-release-x.lock", "build folder guard changed"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let lane = root.join("lane.lock");
            let guard = root.join("lane-release-x.lock");
            let artifact = root.join("artifact");
            std::fs::write(&artifact, "keep").unwrap();
            let claim = std::fs::File::create(&lane).unwrap();
            claim.try_lock().unwrap();
            let result = with_reservation(claim, &guard, Policy::Trim, |git, reservation| {
                let sync = std::fs::File::open(&lane)?;
                sync.try_lock()?;
                let replacement = root.join("replacement");
                std::fs::write(&replacement, "")?;
                std::fs::rename(replacement, root.join(name))?;
                verify_identity(git, reservation, &lane, &guard)?;
                std::fs::remove_file(&artifact)?;
                Ok(0)
            });
            assert_eq!(result.unwrap_err().to_string(), expected);
            assert_eq!(std::fs::read_to_string(artifact).unwrap(), "keep");
        }
    }

    #[test]
    fn guard_contention_refuses_trim_and_empty_but_skips_prune() {
        let tmp = tempfile::tempdir().unwrap();
        let guard = tmp.path().join("lane-release-test.lock");
        let busy = std::fs::File::create(&guard).unwrap();
        busy.try_lock().unwrap();
        for policy in [Policy::Trim, Policy::Empty, Policy::Prune(tmp.path())] {
            let claim = std::fs::File::create(tmp.path().join("lane.lock")).unwrap();
            claim.try_lock().unwrap();
            let result = with_reservation(claim, &guard, policy, |_, _| panic!("second deletion"));
            if matches!(policy, Policy::Prune(_)) {
                assert_eq!(result.unwrap(), 0);
            } else {
                assert_eq!(exit_verdict(result).unwrap(), 77);
            }
        }
    }

    #[test]
    fn malformed_request_does_not_recommend_an_install() {
        for args in [
            &[][..],
            &["lane", "base", "v2"],
            &["lane", "base", "v2", "garbage"],
            &["lane", "base", "v2", "object-prune", "other"],
        ] {
            let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let error = run_checked(
                Path::new("/"),
                &args,
                None,
                fixture_program,
                |_| unreachable!(),
            )
            .unwrap_err();
            assert_eq!(error.to_string(), "malformed cleanup request");
            assert_eq!(exit_verdict(Err(error)).unwrap(), 77);
        }
    }

    #[test]
    fn pending_release_after_scope_check_stops_removal() {
        let tmp = tempfile::tempdir().unwrap();
        let guard = tmp.path().join("lane-release-test.lock");
        for suffix in ["out", "err", "tmp", ""] {
            let pending = guard.with_extension(suffix);
            std::fs::write(&pending, "pending").unwrap();
            let claim = std::fs::File::create(tmp.path().join("lane.lock")).unwrap();
            claim.try_lock().unwrap();
            let result =
                with_reservation(claim, &guard, Policy::Trim, |_, _| panic!("stale removal"));
            assert!(result.unwrap_err().to_string().contains("release pending"));
            std::fs::remove_file(pending).unwrap();
        }
    }

    #[test]
    fn paused_removal_excludes_another_cleanup_but_not_sync() {
        let tmp = tempfile::tempdir().unwrap();
        let lane = tmp.path().join("lane.lock");
        let guard = tmp.path().join("lane-release-test.lock");
        let claim = std::fs::File::create(&lane).unwrap();
        claim.try_lock().unwrap();
        let probe = std::fs::File::create(&guard).unwrap();
        with_reservation(claim, &guard, Policy::Trim, |_, _| {
            let sync = std::fs::File::open(&lane)?;
            sync.try_lock()
                .expect("sync must be able to take lane.lock");
            assert!(matches!(
                probe.try_lock(),
                Err(std::fs::TryLockError::WouldBlock)
            ));
            let second = with_reservation(sync, &guard, Policy::Empty, |_, _| {
                panic!("second deletion")
            });
            assert!(second.is_err());
            Ok(0)
        })
        .unwrap();
        probe.try_lock().unwrap();
    }

    #[test]
    fn old_parent_refused_before_scope_or_consumption() {
        let args = ["lane", "/", "build-trim", "/", "--delete"].map(str::to_owned);
        let err = run_checked(
            Path::new("/"),
            &args,
            None,
            fixture_program,
            |_| unreachable!(),
        )
        .unwrap_err();
        assert!(
            err.is::<Refused>() && err.to_string().contains("install the lane tool"),
            "{err}"
        );
    }

    #[test]
    fn scoped_requests_accept_versioned_forms_and_only_a_fixed_base_prune() {
        // A root with no parent stops every accepted form before verification or removal.
        for (tail, accepted) in [
            (&["build-trim", "/", "--delete"][..], true),
            (&["build-trim", "/", "--wrong"], false),
            (&["build-empty", "/", "--delete", "--skip-busy"], true),
            (&["object-prune", "/"], true),
            (&["object-prune", "/other"], false),
            (&["object-prune", "/", "--max-age-hours", "1"], false),
            (&["object-prune", "/", "/other"], false),
        ] {
            let args: Vec<_> = ["lane", "/", "v2"]
                .iter()
                .chain(tail)
                .map(|s| s.to_string())
                .collect();
            let error = run_checked(
                Path::new("/"),
                &args,
                None,
                fixture_program,
                |_| unreachable!(),
            )
            .unwrap_err()
            .to_string();
            assert_eq!(
                error,
                if accepted {
                    "no volume"
                } else {
                    "malformed cleanup request"
                },
                "{tail:?}"
            );
        }
    }

    #[test]
    fn a_busy_volume_skips_only_prune_before_cleanup() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let target = root.join("target");
        std::fs::create_dir(&target).unwrap();
        let artifact = target.join("keep");
        std::fs::write(&artifact, b"untouched").unwrap();
        let held = std::fs::File::open(root).unwrap();
        held.try_lock().unwrap();
        for policy in [Policy::Trim, Policy::Empty, Policy::Prune(root)] {
            let mut output = Vec::new();
            let result = guarded_policy_since(
                root,
                root,
                std::slice::from_ref(&target),
                policy,
                std::time::Instant::now(),
                &mut output,
                || panic!("cleanup started while volume lock was held"),
            );
            if matches!(policy, Policy::Prune(_)) {
                assert_eq!(result.unwrap(), 0);
                assert_eq!(output, b"prune skipped: the volume is busy\n");
            } else {
                assert!(result.is_err());
                assert!(output.is_empty());
            }
            assert_eq!(std::fs::read(&artifact).unwrap(), b"untouched");
        }
    }

    #[test]
    fn a_busy_lane_skips_only_prune_without_consuming_the_request() {
        let tmp = tempfile::tempdir().unwrap();
        let lock = tmp.path().join("lane.lock");
        let args = ["lane", "base", "object-prune", "base"].map(str::to_owned);
        let record = serde_json::to_string(&("fresh", 10, tmp.path(), &args)).unwrap();
        let request = format!("free\n{record}");
        std::fs::write(&lock, &request).unwrap();
        let held = std::fs::File::open(&lock).unwrap();
        held.try_lock().unwrap();
        for policy in [
            Policy::Trim,
            Policy::Empty,
            Policy::Prune(Path::new("lane")),
        ] {
            let mut output = Vec::new();
            let claim = consume(&lock, "fresh", tmp.path(), &args, || Ok(11));
            let result = cleanup_lock(claim, policy, "lane", &mut output);
            if matches!(policy, Policy::Prune(_)) {
                assert!(result.unwrap().is_none());
                assert_eq!(output, b"prune skipped: the lane is busy\n");
            } else {
                assert!(result.is_err());
                assert!(output.is_empty());
            }
            assert_eq!(std::fs::read_to_string(&lock).unwrap(), request);
        }
    }

    #[test]
    fn prune_never_skips_a_missing_stale_or_foreign_request() {
        let tmp = tempfile::tempdir().unwrap();
        let args = ["lane", "base", "object-prune", "base"].map(str::to_owned);
        for (case, issue, now) in [
            ("missing", None, 11),
            ("stale", Some("expected"), 310),
            ("foreign", Some("other"), 11),
        ] {
            let lock = tmp.path().join(case);
            if let Some(digest) = issue {
                let record = serde_json::to_string(&(digest, 10, tmp.path(), &args)).unwrap();
                std::fs::write(&lock, format!("free\n{record}")).unwrap();
            }
            let claim = consume(&lock, "expected", tmp.path(), &args, || Ok(now));
            let mut output = Vec::new();
            let result = cleanup_lock(claim, Policy::Prune(tmp.path()), "lane", &mut output);
            assert!(result.is_err(), "{case}");
            assert!(output.is_empty(), "{case}");
        }
    }

    #[test]
    fn malformed_request_names_the_lock_and_the_parse_error() {
        let tmp = tempfile::tempdir().unwrap();
        let lock = tmp.path().join("request.lock");
        std::fs::write(&lock, "free\n").unwrap();
        let err = consume(&lock, "digest", tmp.path(), &[], || Ok(11)).unwrap_err();
        let diagnostic = format!("{err:#}");
        assert!(diagnostic.contains(lock.to_str().unwrap()), "{diagnostic}");
        assert!(diagnostic.contains("EOF"), "{diagnostic}");
    }

    #[test]
    fn cleanup_request_accepts_only_the_exact_scope_once() {
        let tmp = tempfile::tempdir().unwrap();
        let lock = tmp.path().join("lane.lock");
        let args = ["lane", "base", "v2", "build-trim", "base", "--delete"].map(str::to_owned);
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
        let held = consume(&lock, "fresh", main, &args, || Ok(11)).unwrap();
        assert!(matches!(
            std::fs::File::open(&lock).unwrap().try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(held);
        assert!(consume(&lock, "fresh", main, &args, || Ok(11)).is_err());
    }

    // One process per test: a sibling thread's child can inherit the locked descriptor.
    #[test]
    fn a_cleanup_request_is_busy_only_while_a_child_holds_its_lock() {
        use std::process::{Command, Stdio};

        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path();
        let lock = main.join("lane.lock");
        let args = ["lane", "base", "v2", "build-trim", "base", "--delete"].map(str::to_owned);
        let record = serde_json::to_string(&("fresh", 10, main, &args)).unwrap();
        for inherit in [false, true] {
            std::fs::write(&lock, format!("free\n{record}")).unwrap();
            let held = std::fs::File::open(&lock).unwrap();
            held.try_lock().unwrap();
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
            let result = consume(&lock, "fresh", main, &args, || Ok(11));
            // wait closes the child's stdin before reaping it.
            let status = child.wait().unwrap();
            assert!(status.success());
            if inherit {
                assert!(matches!(
                    result.unwrap_err().downcast_ref::<std::fs::TryLockError>(),
                    Some(std::fs::TryLockError::WouldBlock)
                ));
                consume(&lock, "fresh", main, &args, || Ok(11)).unwrap();
            } else {
                result.unwrap();
            }
        }
    }

    #[test]
    fn home_outside_the_account_cannot_redirect_lane() {
        // One inherited HOME cannot match both records. Changing the account
        // must change the chosen program without changing the environment.
        for (home, expected) in [
            ("/Users/first", "/Users/first/.local/share/hylla-tools/lane"),
            (
                "/Users/second",
                "/Users/second/.local/share/hylla-tools/lane",
            ),
        ] {
            let path = lane_program(Some(home.into()), 501, |path| {
                Ok((
                    501,
                    if path.ends_with("lane") {
                        0o100755
                    } else {
                        0o040755
                    },
                ))
            })
            .unwrap();
            assert_eq!(path, Path::new(expected));
        }
    }

    fn fixture_program() -> Result<PathBuf> {
        lane_program(Some("/Users/fixture".into()), 501, fixture_metadata)
    }

    fn fixture_metadata(path: &Path) -> std::io::Result<(u32, u32)> {
        match path.to_str() {
            Some("/Users/fixture/.local/share/hylla-tools") => Ok((501, 0o040755)),
            Some("/Users/fixture/.local/share/hylla-tools/lane") => Ok((501, 0o100755)),
            _ => Err(std::io::ErrorKind::NotFound.into()),
        }
    }

    #[test]
    fn missing_lane_returns_77_without_running_the_verifier() {
        let base = "/Volumes/HyllaBuild/hylla-build-wt-example";
        let args = ["/wt-example", base, "v2", "object-prune", base].map(str::to_owned);
        let result = scoped_run(
            Path::new("/fixture"),
            &args,
            None,
            || {
                lane_program(Some("/Users/fixture".into()), 501, |path| {
                    if path.ends_with("lane") {
                        return Err(std::io::ErrorKind::NotFound.into());
                    }
                    fixture_metadata(path)
                })
            },
            |_| panic!("a missing lane program must stop cleanup before verification"),
        );
        assert_eq!(result.unwrap(), 77);
    }

    #[test]
    fn untrusted_lane_or_parent_refuses_cleanup() {
        let home = || Some(PathBuf::from("/Users/fixture"));
        for (entry, good_mode) in [("hylla-tools", 0o040755), ("lane", 0o100755)] {
            for bad in [
                None,
                Some((502, good_mode)),
                Some((501, good_mode | 0o020)),
                Some((501, good_mode | 0o002)),
                Some((501, good_mode & !0o100)),
                Some((501, 0o120755)), // symlink
            ] {
                let result = lane_program(home(), 501, |path| {
                    if path.ends_with(entry) {
                        bad.ok_or_else(|| std::io::ErrorKind::NotFound.into())
                    } else {
                        fixture_metadata(path)
                    }
                });
                let err = result.unwrap_err();
                assert!(
                    err.is::<Refused>() && err.to_string().contains(entry),
                    "{err}"
                );
            }
        }
        let err = lane_program(None, 501, fixture_metadata).unwrap_err();
        assert!(err.is::<Refused>() && err.to_string().contains("home"));
    }

    #[test]
    fn worker_names_the_operation_and_exact_targets_to_the_verifier() {
        for operation in ["build-trim", "build-empty", "object-prune"] {
            let cmd = verifier(
                &fixture_program().unwrap(),
                Path::new("main"),
                "lane",
                Path::new("base"),
                operation,
                &[PathBuf::from("target")],
            );
            assert_eq!(
                cmd.get_program(),
                "/Users/fixture/.local/share/hylla-tools/lane"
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
