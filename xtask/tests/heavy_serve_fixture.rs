//! **Fixture proof only.** `heavy serve-fixture` as an operator runs it, through
//! [`xtask::heavy_queue::acceptance`], which holds the reservation checks, the preflight, the
//! evidence folder and its records. This file reads the variables and gives the library plain
//! values: `HQ_FIXTURE_VOLUME`, the mounted build volume by its canonical path;
//! `HQ_FIXTURE_RESERVATION` and `HQ_FIXTURE_RESERVATION_LINE`, the slot folder orch took by hand
//! and the line its holder file carries; `HQ_FIXTURE_RUSTC`, the pinned rustc, as in
//! `heavy_queue_fixture`; and `HQ_FIXTURE_RUSTC_SHA256` and `HQ_FIXTURE_CARGO_SHA256`, the
//! reviewed digests when set. With any required variable unset the live case fails and says why.
//!
//! Only the cases that run the built `heavy` live here: the live case, the refusal cases and
//! `heavy accept --help`; no case but the live one runs a real acceptance. A
//! refusal case runs `heavy` in a scratch folder of its own in the system's temporary folder,
//! made new by that case and removed by it. The cases that check the library's checks and records
//! alone, with no built binary and no variable, are unit tests in
//! `xtask/src/heavy_queue/acceptance.rs`.
//!
//! No default test run selects this target (`test = false`): it runs only by name under
//! `cargo test` (`--test heavy_serve_fixture`), as the heavy queue's verification steps in
//! `xtask/src/heavy_queue/mod.rs` run it.
#![cfg(target_os = "macos")]

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use xtask::heavy_queue::acceptance::{
    ACCEPT_REFUSED, BUILD_VOLUME, CARGO_SHA256_VAR, INSTALL_ROOT, LINE_VAR, LiveInputs, Outcome,
    RESERVATION_VAR, RUSTC_SHA256_VAR, RUSTC_VAR, VOLUME_VAR, run_live,
};
use xtask::heavy_queue::lock_slots::FLOOR_GIB;

/// The longest a refusal case waits on heavy, which refuses at once.
const QUICK_LIMIT: Duration = Duration::from_secs(60);
/// Plain `heavy serve`'s refusal.
const SERVE_REFUSED: &str = "heavy: serve: no trusted issuer in this build";

/// A folder of a refusal case's own in the system's temporary folder, made new under a name no
/// other case or run takes, so removing it removes only what the case made. A case that panics
/// keeps it and names it.
struct Scratch {
    path: PathBuf,
}

impl Scratch {
    fn new() -> Result<Self, String> {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let temp = std::env::temp_dir()
            .canonicalize()
            .map_err(|e| format!("cannot resolve the temporary folder: {e}"))?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let path = temp.join(format!(
            "hq-serve-fixture-case-{}-{nanos}-{}",
            std::process::id(),
            MADE.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir(&path).map_err(|e| format!("cannot make {}: {e}", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!("keeping {}: the case failed", self.path.display());
            return;
        }
        // No link is followed, so nothing outside the folder is removed.
        if let Err(e) = fs::remove_dir_all(&self.path) {
            eprintln!("cannot remove {}: {e}", self.path.display());
        }
    }
}

/// The mounted build volume `HQ_FIXTURE_VOLUME` names, by its canonical path.
fn volume() -> Result<PathBuf, String> {
    let named = PathBuf::from(std::env::var_os(VOLUME_VAR).ok_or_else(|| {
        format!(
            "{VOLUME_VAR} is not set: name the mounted build volume (on this Mac \
             {BUILD_VOLUME}); this case is required and never passes without it"
        )
    })?);
    let found = named
        .canonicalize()
        .map_err(|e| format!("{VOLUME_VAR} {} cannot be resolved: {e}", named.display()))?;
    if found != named {
        return Err(format!(
            "{VOLUME_VAR} {} is not a canonical path",
            named.display()
        ));
    }
    Ok(found)
}

/// What one quick run of `heavy` did.
struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// A new owner-only file at `path`, as the live run makes its files; an error when one is there.
fn new_file(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// A new file `name` in `dir` for one of heavy's outputs.
fn output_file(dir: &Path, name: &str) -> Result<File, String> {
    let path = dir.join(name);
    new_file(&path).map_err(|e| format!("cannot make {}: {e}", path.display()))
}

/// Runs `heavy` with `args` in `dir` for a refusal case, and removes its output files after. It
/// runs as the live run does: a cleared environment, no stdin, its output in new files in `dir`,
/// and its own process group, so no signal to the caller's group reaches it.
fn run_quick<S: AsRef<OsStr>>(dir: &Path, args: &[S]) -> Result<Ran, String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_heavy"))
        .args(args)
        .env_clear()
        .env("LANG", "C")
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(output_file(dir, "heavy.stdout")?)
        .stderr(output_file(dir, "heavy.stderr")?)
        .process_group(0)
        .spawn()
        .map_err(|e| format!("cannot start heavy: {e}"))?;
    let deadline = Instant::now() + QUICK_LIMIT;
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) if Instant::now() >= deadline => {
                return Err(format!(
                    "heavy pid {} did not end within {}s; it was sent no signal",
                    child.id(),
                    QUICK_LIMIT.as_secs()
                ));
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("heavy's state cannot be read: {e}")),
        }
    };
    let read = |name: &str| {
        let path = dir.join(name);
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        fs::remove_file(&path).map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
        Ok::<_, String>(text)
    };
    Ok(Ran {
        code,
        stdout: read("heavy.stdout")?,
        stderr: read("heavy.stderr")?,
    })
}

/// The names in `dir`.
fn names_in(dir: &Path) -> Result<Vec<String>, String> {
    let list = |e: std::io::Error| format!("cannot list {}: {e}", dir.display());
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).map_err(list)? {
        names.push(
            entry
                .map_err(list)?
                .file_name()
                .to_string_lossy()
                .into_owned(),
        );
    }
    names.sort();
    Ok(names)
}

/// Whether `path` is gone, read without following a link; an error when that cannot be told.
fn gone(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(true),
        Err(e) => Err(format!("{} cannot be checked: {e}", path.display())),
    }
}

/// A path as a TOML basic string; the paths here need no escape.
fn quoted(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not UTF-8", path.display()))?;
    if text.contains(['"', '\\']) {
        return Err(format!("{text} needs TOML escapes"));
    }
    Ok(format!("\"{text}\""))
}

/// A serve-fixture config whose folders and gate marker lie under `base`, with the service's
/// floor, a stand-in rustc, `digest` as both reviewed digests and a fixed correlation: every
/// key the service reads, so the case reaches the check it is about.
fn config_text(base: &Path, digest: &str) -> Result<String, String> {
    Ok(format!(
        "state_root = {}\n\
         lock_root = {}\n\
         disk = {}\n\
         floor_gib = {FLOOR_GIB}\n\
         gate_marker = {}\n\
         fixture_rustc = {}\n\
         fixture_rustc_sha256 = \"{digest}\"\n\
         fixture_cargo_sha256 = \"{digest}\"\n\
         receipt_dir = {}\n\
         run_correlation = \"0123456789abcdef\"\n",
        quoted(&base.join("state-root"))?,
        quoted(&base.join("locks"))?,
        quoted(base)?,
        quoted(&base.join("gate-e2e-running"))?,
        quoted(Path::new("/opt/tc/bin/rustc"))?,
        quoted(&base.join("receipts"))?,
    ))
}

#[test]
fn serve_fixture_builds_once_through_a_private_service_and_stops_clean() {
    if let Err(why) = live_case() {
        panic!("{why}");
    }
}

/// The live case: the volume read and resolved, then the library's live run with the variables.
fn live_case() -> Result<(), String> {
    let volume = volume()?;
    let outcome = run_live(LiveInputs {
        heavy: PathBuf::from(env!("CARGO_BIN_EXE_heavy")),
        volume,
        reservation: std::env::var_os(RESERVATION_VAR),
        line: std::env::var_os(LINE_VAR),
        rustc: std::env::var_os(RUSTC_VAR),
        rustc_sha256: std::env::var(RUSTC_SHA256_VAR).ok(),
        cargo_sha256: std::env::var(CARGO_SHA256_VAR).ok(),
    })?;
    match outcome {
        Outcome::Completed => Ok(()),
        Outcome::Unresolved { evidence, reasons } => {
            let shown = evidence.display();
            Err(format!(
                "{}\nkeeping {shown} on disk with everything in it; the reservation stays \
                 held. Leave both as they are, and tell orch this folder's path",
                reasons.join("\n")
            ))
        }
    }
}

#[test]
fn a_config_with_a_service_key_is_refused_before_anything_is_made() {
    let scratch = Scratch::new().unwrap();
    let base = &scratch.path;
    fs::create_dir(base.join("state-root")).unwrap();
    fs::create_dir(base.join("locks")).unwrap();
    let digest = "a".repeat(64);
    let text = config_text(base, &digest).unwrap();
    let text = format!(
        "{text}[holders]\ndemo = {}\n",
        quoted(&base.join("lane")).unwrap()
    );
    let config = base.join("serve-fixture.toml");
    new_file(&config)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .unwrap();
    let ran = run_quick(
        base,
        &[
            OsStr::new("serve-fixture"),
            OsStr::new("--config"),
            config.as_os_str(),
        ],
    )
    .unwrap();
    assert_eq!(ran.code, Some(64), "{}{}", ran.stdout, ran.stderr);
    assert!(
        ran.stderr.contains("`holders`") && ran.stderr.contains("service's config"),
        "{}",
        ran.stderr
    );
    assert_eq!(names_in(&base.join("state-root")).unwrap().len(), 0);
    assert_eq!(names_in(&base.join("locks")).unwrap().len(), 0);
}

#[test]
fn plain_serve_still_refuses_and_serve_fixture_takes_no_socket() {
    let scratch = Scratch::new().unwrap();
    let base = &scratch.path;
    let ran = run_quick(base, &["serve"]).unwrap();
    assert_eq!(ran.code, Some(1), "{}{}", ran.stdout, ran.stderr);
    assert!(ran.stderr.contains(SERVE_REFUSED), "{}", ran.stderr);
    let config = base.join("serve-fixture.toml");
    let socket = base.join("sock");
    let ran = run_quick(
        base,
        &[
            OsStr::new("--socket"),
            socket.as_os_str(),
            OsStr::new("serve-fixture"),
            OsStr::new("--config"),
            config.as_os_str(),
        ],
    )
    .unwrap();
    assert_eq!(ran.code, Some(64), "{}{}", ran.stdout, ran.stderr);
    assert!(ran.stderr.contains("takes no --socket"), "{}", ran.stderr);
    assert!(gone(&socket).unwrap());
}

#[test]
fn accept_help_exits_zero() {
    let scratch = Scratch::new().unwrap();
    let base = &scratch.path;
    let ran = run_quick(base, &["accept", "--help"]).unwrap();
    assert_eq!(ran.code, Some(0), "{}{}", ran.stdout, ran.stderr);
    assert!(
        ran.stdout.starts_with("usage: heavy accept"),
        "{}",
        ran.stdout
    );
    assert_eq!(names_in(base).unwrap().len(), 0);
}

#[test]
fn accept_outside_the_install_root_refuses_in_one_line_and_makes_nothing() {
    // The built `heavy` here is the test profile's, which unwinds on panic. A build that aborts
    // on panic, such as a release one, refuses first with its own reason, and this case fails.
    let scratch = Scratch::new().unwrap();
    let base = &scratch.path;
    // The real volume is only read: a folder of this line's run is there afterwards only if it was
    // there before.
    let correlation: String = Sha256::digest(b"y")
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    let evidence = Path::new(BUILD_VOLUME).join(format!("hq-serve-fixture-{correlation}"));
    let absent_before = gone(&evidence).unwrap();
    let ran = run_quick(base, &["accept", "--reservation", "/x", "--line", "y"]).unwrap();
    assert_eq!(
        ran.code,
        Some(ACCEPT_REFUSED),
        "{}{}",
        ran.stdout,
        ran.stderr
    );
    let lines: Vec<&str> = ran.stdout.lines().collect();
    assert_eq!(lines.len(), 1, "{}", ran.stdout);
    let line = lines[0];
    assert!(line.starts_with("heavy accept: REFUSED: "), "{line}");
    assert!(
        line.contains(&format!("is not installed in a folder of {INSTALL_ROOT}")),
        "{line}"
    );
    assert!(line.ends_with("; nothing was made"), "{line}");
    assert_eq!(ran.stderr, "");
    // Nothing beside the case, and no new evidence folder for this line on the volume.
    assert_eq!(names_in(base).unwrap().len(), 0);
    assert_eq!(
        gone(&evidence).unwrap(),
        absent_before,
        "{}",
        evidence.display()
    );
}
