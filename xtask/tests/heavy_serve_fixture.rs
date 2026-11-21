//! **Fixture proof only.** `heavy serve-fixture` as an operator runs it: the built `heavy` binary
//! with a config of its own, a private service with no socket, one in-memory requester and the
//! fixture runner's fixed offline job, under the real admission checks.
//!
//! Every folder is one this test owns: a temporary folder on the mounted build volume
//! `HQ_FIXTURE_VOLUME` holds the config, the state root and the lock root, so the run takes one
//! of this test's own slots, never a real one, and never waits on the slot its own heavy-run
//! wrapper holds. The gate's marker the config names is an owned path that does not exist, so this
//! case never meets a gate hold: the lock slots' unit tests (`the_gate_marker_holds_admission`)
//! cover that hold. The free-space floor and the volume's mount are read as they are. The command makes the empty
//! folder `hylla-build-hq-demo-<random>` on the volume and must remove it.
//!
//! `HQ_FIXTURE_RUSTC` is the pinned rustc, as in `heavy_queue_fixture`: the exact installed 1.99.0
//! toolchain's own `bin/rustc`, never a rustup proxy. The reviewed digests come from
//! `HQ_FIXTURE_RUSTC_SHA256` and `HQ_FIXTURE_CARGO_SHA256` when set, else the test computes them
//! from the binaries it chose, and is then its own reviewer. With either variable unset the live
//! case fails and says why. No default test run selects this target (`test = false`); the heavy
//! queue's verification steps in `xtask/src/heavy_queue/mod.rs` run it by name.
//!
//! A failed live case keeps its temporary folder and prints where it is, and the demo's build
//! folder on the volume when stderr named the state folder, since a run that did not stop cleanly
//! may still use them.
#![cfg(target_os = "macos")]

use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use xtask::heavy_queue::config::{personal_tool_state_in, valid_sha256};
use xtask::heavy_queue::fixture_runner::{check_digest, sha256_file};
use xtask::heavy_run::LOCK_DIRS;

const RUSTC_VAR: &str = "HQ_FIXTURE_RUSTC";
const VOLUME_VAR: &str = "HQ_FIXTURE_VOLUME";
/// The longest one serve-fixture run may take before the test stops it and fails.
const RUN_LIMIT: Duration = Duration::from_secs(600);
/// The fixture build's own line.
const COMPILING: &str = "Compiling hq-fixture v0.1.0";
/// Plain `heavy serve`'s refusal.
const SERVE_REFUSED: &str = "heavy: serve: no trusted issuer in this build";

/// The pinned rustc `HQ_FIXTURE_RUSTC` names, made canonical, in no Cargo home and in no part of a
/// rustup home but one installed toolchain.
fn pinned_rustc() -> PathBuf {
    let rustc = PathBuf::from(std::env::var_os(RUSTC_VAR).unwrap_or_else(|| {
        panic!(
            "{RUSTC_VAR} is not set: name the exact installed 1.99.0 toolchain's bin/rustc \
             (no rustup proxy); this case is required and never passes without it"
        )
    }));
    let rustc = rustc
        .canonicalize()
        .unwrap_or_else(|e| panic!("{RUSTC_VAR} {} cannot be resolved: {e}", rustc.display()));
    if let Some(home) = personal_tool_state_in(&rustc) {
        panic!(
            "{RUSTC_VAR} {} lies in a {home} folder outside one installed toolchain",
            rustc.display()
        );
    }
    rustc
}

/// `bin/cargo` in the pinned rustc's canonical sysroot, found once the rustc's bytes give the
/// reviewed digest.
fn pinned_cargo() -> &'static Path {
    static CARGO: OnceLock<PathBuf> = OnceLock::new();
    CARGO.get_or_init(|| {
        let rustc = pinned_rustc();
        check_digest(&rustc, &reviewed_rustc()).unwrap_or_else(|e| panic!("{e}"));
        let home = tempfile::tempdir().unwrap();
        let out = Command::new(&rustc)
            .args(["--print", "sysroot"])
            .env_clear()
            .env("HOME", home.path())
            .env("RUSTUP_HOME", home.path().join("rustup"))
            .env("CARGO_HOME", home.path().join("cargo"))
            .output()
            .unwrap_or_else(|e| panic!("cannot run {} --print sysroot: {e}", rustc.display()));
        assert!(
            out.status.success(),
            "{} --print sysroot failed with {}: {}",
            rustc.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let sysroot = String::from_utf8(out.stdout).expect("the sysroot path is UTF-8");
        let tc = Path::new(sysroot.trim())
            .canonicalize()
            .unwrap_or_else(|e| panic!("cannot resolve the sysroot {}: {e}", sysroot.trim()));
        tc.join("bin").join("cargo")
    })
}

/// The reviewed digest from `var` when set, else the digest of `binary` as it is now.
fn reviewed_digest(var: &str, binary: &Path) -> String {
    match std::env::var(var) {
        Ok(digest) => {
            assert!(
                valid_sha256(&digest),
                "{var} is not 64 lowercase hex digits"
            );
            digest
        }
        Err(_) => sha256_file(binary)
            .unwrap_or_else(|e| panic!("cannot take the digest of {}: {e}", binary.display())),
    }
}

fn reviewed_rustc() -> String {
    reviewed_digest("HQ_FIXTURE_RUSTC_SHA256", &pinned_rustc())
}

/// The mounted build volume `HQ_FIXTURE_VOLUME` names, by its canonical path.
fn volume() -> PathBuf {
    let named = PathBuf::from(std::env::var_os(VOLUME_VAR).unwrap_or_else(|| {
        panic!(
            "{VOLUME_VAR} is not set: name the mounted build volume (on this Mac \
             /Volumes/HyllaBuild); this case is required and never passes without it"
        )
    }));
    let found = named
        .canonicalize()
        .unwrap_or_else(|e| panic!("{VOLUME_VAR} {} cannot be resolved: {e}", named.display()));
    assert_eq!(found, named, "{VOLUME_VAR} is not a canonical path");
    found
}

/// What one run of the built `heavy` did.
struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Runs the built `heavy` with `args`, a cleared environment and no stdin, its output in files
/// under `dir` that it removes after. A run past [`RUN_LIMIT`] is killed, through its own child
/// handle, and has no code.
fn run_heavy<S: AsRef<OsStr>>(dir: &Path, args: &[S]) -> Ran {
    let out_path = dir.join("heavy.stdout");
    let err_path = dir.join("heavy.stderr");
    let mut child = Command::new(env!("CARGO_BIN_EXE_heavy"))
        .args(args)
        .env_clear()
        .env("LANG", "C")
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(File::create(&out_path).unwrap())
        .stderr(File::create(&err_path).unwrap())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + RUN_LIMIT;
    let code = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let stdout = fs::read_to_string(&out_path).unwrap_or_default();
    let stderr = fs::read_to_string(&err_path).unwrap_or_default();
    fs::remove_file(&out_path).unwrap();
    fs::remove_file(&err_path).unwrap();
    Ran {
        code,
        stdout,
        stderr,
    }
}

/// A path as a TOML basic string; the paths here need no escape.
fn quoted(path: &Path) -> String {
    let text = path.to_str().expect("the path is UTF-8");
    assert!(!text.contains(['"', '\\']), "{text} needs TOML escapes");
    format!("\"{text}\"")
}

/// A serve-fixture config: the given folders, an owned gate marker, a 25 GiB floor, the pinned
/// rustc and the digests.
fn config_text(base: &Path, disk: &Path, rustc: &Path, digests: (&str, &str)) -> String {
    format!(
        "state_root = {}\n\
         lock_root = {}\n\
         disk = {}\n\
         floor_gib = 25\n\
         gate_marker = {}\n\
         fixture_rustc = {}\n\
         fixture_rustc_sha256 = \"{}\"\n\
         fixture_cargo_sha256 = \"{}\"\n",
        quoted(&base.join("state-root")),
        quoted(&base.join("locks")),
        quoted(disk),
        quoted(&base.join("gate-e2e-running")),
        quoted(rustc),
        digests.0,
        digests.1,
    )
}

/// The position of the first of `lines` that `matches`, or why it is missing.
fn find(lines: &[&str], what: &str, matches: impl Fn(&str) -> bool) -> Result<usize, String> {
    lines
        .iter()
        .position(|line| matches(line))
        .ok_or_else(|| format!("no {what} line"))
}

#[test]
fn serve_fixture_builds_once_through_a_private_service_and_stops_clean() {
    let volume = volume();
    let rustc = pinned_rustc();
    let digests = (
        reviewed_rustc(),
        reviewed_digest("HQ_FIXTURE_CARGO_SHA256", pinned_cargo()),
    );
    let tmp = tempfile::Builder::new()
        .prefix("hq-serve-fixture")
        .tempdir_in(&volume)
        .unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let state_root = base.join("state-root");
    let lock_root = base.join("locks");
    fs::create_dir(&state_root).unwrap();
    fs::create_dir(&lock_root).unwrap();
    let config = base.join("serve-fixture.toml");
    fs::write(
        &config,
        config_text(&base, &volume, &rustc, (&digests.0, &digests.1)),
    )
    .unwrap();

    let ran = run_heavy(
        &base,
        &[
            OsStr::new("serve-fixture"),
            OsStr::new("--config"),
            config.as_os_str(),
        ],
    );
    let shown = format!(
        "exit {:?}\nstdout:\n{}\nstderr:\n{}",
        ran.code, ran.stdout, ran.stderr
    );
    let checked = check_run(&ran, &volume, &state_root, &lock_root);
    if let Err(why) = checked {
        keep(
            tmp,
            demo_build_folder(&ran.stderr, &volume).as_deref(),
            &why,
        );
        panic!("{why}\n{shown}");
    }
    eprintln!("{shown}");
}

/// Every check of a serve-fixture run that passed, or the first that failed.
fn check_run(ran: &Ran, volume: &Path, state_root: &Path, lock_root: &Path) -> Result<(), String> {
    if ran.code != Some(0) {
        return Err(format!("serve-fixture exited {:?}, not 0", ran.code));
    }
    let lines: Vec<&str> = ran.stdout.lines().collect();
    let ready = find(&lines, "ready", |l| l == "serve-fixture: ready")?;
    let submitted = find(&lines, "submitted", |l| {
        l.starts_with("serve-fixture: submitted ")
    })?;
    let id = lines[submitted]["serve-fixture: submitted ".len()..].to_string();
    if !id.starts_with('r') || id[1..].parse::<u64>().is_err() {
        return Err(format!("{id:?} is not a run id"));
    }
    let submits = lines
        .iter()
        .filter(|l| l.starts_with("serve-fixture: submitted "))
        .count();
    if submits != 1 {
        return Err(format!("{submits} submitted lines, not one"));
    }
    let want = format!("serve-fixture: result {id} ok exit 0");
    let result = find(&lines, "ok result", |l| l == want)?;
    let starts = find(&lines, "one-start", |l| l == "serve-fixture: starts 1")?;
    let compiling = find(&lines, COMPILING, |l| {
        l.starts_with("serve-fixture: | ") && l.contains(COMPILING)
    })?;
    let stopped = find(&lines, "stopped", |l| l == "serve-fixture: stopped")?;
    let order = [ready, submitted, result, starts, compiling, stopped];
    if !order.windows(2).all(|w| w[0] < w[1]) || stopped != lines.len() - 1 {
        return Err(format!(
            "the lines are out of order: {order:?} of {}",
            lines.len()
        ));
    }
    let fresh = state_folder(&ran.stderr).ok_or("stderr names no state folder")?;
    if fresh.parent() != Some(state_root) {
        return Err(format!("{} is not in the state root", fresh.display()));
    }
    if fresh.exists() {
        return Err(format!(
            "the state folder {} is still there",
            fresh.display()
        ));
    }
    let left: Vec<_> = fs::read_dir(state_root).unwrap().collect();
    if !left.is_empty() {
        return Err(format!("the state root still holds {left:?}"));
    }
    let build = demo_build_folder(&ran.stderr, volume).ok_or("the state folder has no name")?;
    if fs::symlink_metadata(&build).is_ok() {
        return Err(format!(
            "the build folder {} is still there",
            build.display()
        ));
    }
    for lock in LOCK_DIRS {
        if fs::symlink_metadata(lock_root.join(lock)).is_ok() {
            return Err(format!("the owned slot {lock} is not free"));
        }
    }
    let locks: Vec<_> = fs::read_dir(lock_root).unwrap().collect();
    if !locks.is_empty() {
        return Err(format!("the lock root still holds {locks:?}"));
    }
    Ok(())
}

/// The fresh state folder the command named on `stderr`.
fn state_folder(stderr: &str) -> Option<PathBuf> {
    stderr
        .lines()
        .find_map(|l| l.strip_prefix("serve-fixture: state folder "))
        .map(PathBuf::from)
}

/// The build folder the command makes on `volume` for the state folder it named on `stderr`.
fn demo_build_folder(stderr: &str, volume: &Path) -> Option<PathBuf> {
    let name = state_folder(stderr)?
        .file_name()?
        .to_string_lossy()
        .into_owned();
    Some(volume.join(format!("hylla-build-{name}")))
}

/// Keeps the test's folder on disk, since a run that did not stop cleanly may still use it, and
/// names the demo's build folder on the volume, which lies outside it.
fn keep(tmp: TempDir, build: Option<&Path>, why: &str) {
    let path = tmp.keep();
    eprintln!("keeping {} on disk: {why}", path.display());
    match build {
        Some(build) => eprintln!(
            "the demo's build folder {} is outside it; remove it too once no run uses it",
            build.display()
        ),
        None => eprintln!("stderr named no state folder, so the demo's build folder is unknown"),
    }
}

#[test]
fn a_config_with_a_service_key_is_refused_before_anything_is_made() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    fs::create_dir(base.join("state-root")).unwrap();
    fs::create_dir(base.join("locks")).unwrap();
    let digest = "a".repeat(64);
    let text = format!(
        "{}[holders]\ndemo = {}\n",
        config_text(
            &base,
            &base,
            Path::new("/opt/tc/bin/rustc"),
            (&digest, &digest)
        ),
        quoted(&base.join("lane"))
    );
    let config = base.join("serve-fixture.toml");
    fs::write(&config, text).unwrap();
    let ran = run_heavy(
        &base,
        &[
            OsStr::new("serve-fixture"),
            OsStr::new("--config"),
            config.as_os_str(),
        ],
    );
    assert_eq!(ran.code, Some(64), "{}{}", ran.stdout, ran.stderr);
    assert!(
        ran.stderr.contains("`holders`") && ran.stderr.contains("service's config"),
        "{}",
        ran.stderr
    );
    assert_eq!(fs::read_dir(base.join("state-root")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(base.join("locks")).unwrap().count(), 0);
}

#[test]
fn plain_serve_still_refuses_and_serve_fixture_takes_no_socket() {
    let tmp = tempfile::tempdir().unwrap();
    let ran = run_heavy(tmp.path(), &["serve"]);
    assert_eq!(ran.code, Some(1), "{}{}", ran.stdout, ran.stderr);
    assert!(ran.stderr.contains(SERVE_REFUSED), "{}", ran.stderr);
    let config = tmp.path().join("serve-fixture.toml");
    let socket = tmp.path().join("sock");
    let ran = run_heavy(
        tmp.path(),
        &[
            OsStr::new("--socket"),
            socket.as_os_str(),
            OsStr::new("serve-fixture"),
            OsStr::new("--config"),
            config.as_os_str(),
        ],
    );
    assert_eq!(ran.code, Some(64), "{}{}", ran.stdout, ran.stderr);
    assert!(ran.stderr.contains("takes no --socket"), "{}", ran.stderr);
    assert!(!socket.exists());
}
