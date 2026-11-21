//! **Fixture proof only.** `heavy serve-fixture` as an operator runs it, through
//! [`xtask::heavy_queue::acceptance`], which holds the reservation checks, the preflight, the
//! evidence folder and its records. This file reads the variables and gives the library plain
//! values: `HQ_FIXTURE_VOLUME`, the mounted build volume by its canonical path;
//! `HQ_FIXTURE_RESERVATION` and `HQ_FIXTURE_RESERVATION_LINE`, the slot folder orch took by hand
//! and the line its holder file carries; `HQ_FIXTURE_RUSTC`, the pinned rustc, as in
//! `heavy_queue_fixture`; and `HQ_FIXTURE_RUSTC_SHA256` and `HQ_FIXTURE_CARGO_SHA256`, the
//! reviewed digests when set. With any required variable unset the live case fails and says why.
//!
//! Only the cases that run the built `heavy` live here: the live case and the refusal cases. A
//! refusal case runs `heavy` in a scratch folder of its own in the system's temporary folder,
//! made and removed through the library's [`Owned`], which refuses every real slot. The cases
//! that check the library's checks and records alone, with no built binary and no variable, are
//! unit tests in `xtask/src/heavy_queue/acceptance.rs`.
//!
//! No default test run selects this target (`test = false`): it runs only by name under
//! `cargo test` (`--test heavy_serve_fixture`), as the heavy queue's verification steps in
//! `xtask/src/heavy_queue/mod.rs` run it.
#![cfg(target_os = "macos")]

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use xtask::heavy_queue::acceptance::{
    BUILD_VOLUME, CARGO_SHA256_VAR, Folders, LINE_VAR, LiveInputs, Outcome, Owned, RESERVATION_VAR,
    RUSTC_SHA256_VAR, RUSTC_VAR, VOLUME_VAR, Waited, config_text, gone, names_in, quoted,
    real_slots, run_live, spawn_heavy, wait_within,
};

/// The longest a refusal case waits on heavy, which refuses at once.
const QUICK_LIMIT: Duration = Duration::from_secs(60);
/// Plain `heavy serve`'s refusal.
const SERVE_REFUSED: &str = "heavy: serve: no trusted issuer in this build";

/// Every real slot no case may change: the build volume's, the named volume's, and the named
/// reservation, as the variables give them now.
fn real_slots_now() -> Vec<PathBuf> {
    let volume = std::env::var_os(VOLUME_VAR).map(PathBuf::from);
    let reservation = std::env::var_os(RESERVATION_VAR).map(PathBuf::from);
    real_slots(volume.as_deref(), reservation.as_deref())
}

/// A folder of a refusal case's own in the system's temporary folder, made and removed through
/// [`Owned`]. A case that panics keeps it and names it.
struct Scratch {
    owned: Owned,
    path: PathBuf,
}

impl Scratch {
    fn new() -> Result<Self, String> {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let owned = Owned::refusing(real_slots_now());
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
        owned.create_dir(&path)?;
        Ok(Self { owned, path })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!("keeping {}: the case failed", self.path.display());
            return;
        }
        if let Err(e) = self.owned.remove_tree(&self.path) {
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

/// Runs `heavy` with `args` in `dir` for a refusal case, and removes its output files after.
fn run_quick<S: AsRef<OsStr>>(owned: &Owned, dir: &Path, args: &[S]) -> Result<Ran, String> {
    let mut child = spawn_heavy(owned, Path::new(env!("CARGO_BIN_EXE_heavy")), dir, args)?;
    let code = match wait_within(&mut child, QUICK_LIMIT) {
        Waited::Ended(status) => status.code(),
        Waited::Running => {
            return Err(format!(
                "heavy pid {} did not end within {}s; it was sent no signal",
                child.id(),
                QUICK_LIMIT.as_secs()
            ));
        }
        Waited::Unknown(e) => return Err(format!("heavy's state cannot be read: {e}")),
    };
    let read = |name: &str| {
        let path = dir.join(name);
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        owned.remove_file(&path)?;
        Ok::<_, String>(text)
    };
    Ok(Ran {
        code,
        stdout: read("heavy.stdout")?,
        stderr: read("heavy.stderr")?,
    })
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
    let owned = &scratch.owned;
    owned.create_dir(&base.join("state-root")).unwrap();
    owned.create_dir(&base.join("locks")).unwrap();
    let digest = "a".repeat(64);
    let text = config_text(&Folders {
        base,
        disk: base,
        gate_marker: &base.join("gate-e2e-running"),
        rustc: Path::new("/opt/tc/bin/rustc"),
        digests: (&digest, &digest),
        correlation: "0123456789abcdef",
    })
    .unwrap();
    let text = format!(
        "{text}[holders]\ndemo = {}\n",
        quoted(&base.join("lane")).unwrap()
    );
    owned
        .publish(base, "serve-fixture.toml", text.as_bytes())
        .unwrap();
    let config = base.join("serve-fixture.toml");
    let ran = run_quick(
        owned,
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
    let ran = run_quick(&scratch.owned, base, &["serve"]).unwrap();
    assert_eq!(ran.code, Some(1), "{}{}", ran.stdout, ran.stderr);
    assert!(ran.stderr.contains(SERVE_REFUSED), "{}", ran.stderr);
    let config = base.join("serve-fixture.toml");
    let socket = base.join("sock");
    let ran = run_quick(
        &scratch.owned,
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
