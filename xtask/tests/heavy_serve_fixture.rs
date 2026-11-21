//! **Fixture proof only.** `heavy serve-fixture` as an operator runs it, through
//! [`xtask::heavy_queue::acceptance`], which holds the reservation checks, the preflight, the
//! evidence folder and its records. This file reads the variables and gives the library plain
//! values: `HQ_FIXTURE_VOLUME`, the mounted build volume by its canonical path;
//! `HQ_FIXTURE_RESERVATION` and `HQ_FIXTURE_RESERVATION_LINE`, the slot folder orch took by hand
//! and the line its holder file carries; `HQ_FIXTURE_RUSTC`, the pinned rustc, as in
//! `heavy_queue_fixture`; and `HQ_FIXTURE_RUSTC_SHA256` and `HQ_FIXTURE_CARGO_SHA256`, the
//! reviewed digests when set. With any required variable unset the live case fails and says why.
//!
//! The refusal cases run the built `heavy` in a scratch folder of their own in the system's
//! temporary folder, made and removed through the library's [`Owned`], which refuses every real
//! slot. The other cases check the library's checks and records through its public API.
//!
//! No default test run selects this target (`test = false`): it runs only by name under
//! `cargo test` (`--test heavy_serve_fixture`), as the heavy queue's verification steps in
//! `xtask/src/heavy_queue/mod.rs` run it.
#![cfg(target_os = "macos")]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use xtask::heavy_queue::acceptance::{
    BUILD_VOLUME, CARGO_SHA256_VAR, Folders, KeepOnPanic, LINE_VAR, LOCKFILE, LiveInputs, OUTCOME,
    Outcome, Owned, RESERVATION_VAR, RUSTC_SHA256_VAR, RUSTC_VAR, Reservation, VOLUME_VAR, Waited,
    check_holder, check_receipts, config_text, correlation, gone, heavy_reap, names_in, quoted,
    real_slots, recheck_holder, reservation_of, run_live, spawn_heavy, wait_within,
};
use xtask::heavy_run::{HOLDER_FILE, LOCK_DIRS};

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

/// A stand-in volume in a scratch folder, with a stand-in reservation holding `line`.
fn stand_in(scratch: &Scratch, line: &str) -> (PathBuf, Reservation) {
    let volume = scratch.path.join("volume");
    scratch.owned.create_dir(&volume).unwrap();
    let dir = volume.join(LOCK_DIRS[0]);
    scratch.owned.create_dir(&dir).unwrap();
    scratch
        .owned
        .publish(&dir, HOLDER_FILE, line.as_bytes())
        .unwrap();
    (
        volume,
        Reservation {
            dir,
            line: line.strip_suffix('\n').unwrap_or(line).to_string(),
        },
    )
}

#[test]
fn the_owned_helper_refuses_every_write_rename_and_remove_at_or_under_the_reservation() {
    let scratch = Scratch::new().unwrap();
    let (volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
    let res = &reservation.dir;
    let holder = res.join(HOLDER_FILE);
    let before = fs::read(&holder).unwrap();
    scratch.owned.create_dir(&volume.join("beside")).unwrap();
    let link = volume.join("link");
    scratch.owned.symlink(res, &link).unwrap();
    let climbing = volume
        .join("beside")
        .join("..")
        .join(LOCK_DIRS[0])
        .join("x");
    let guarded = Owned::refusing(vec![res.clone()]);

    let refused = [
        guarded.create_dir(res),
        guarded.create_dir(&res.join("inner")),
        guarded.create_new(&holder).map(drop),
        guarded.create_new(&res.join("new")).map(drop),
        guarded.publish(res, HOLDER_FILE, b"other\n"),
        guarded.publish(res, "new", b"other\n"),
        guarded.symlink(&volume, &res.join("link")),
        guarded.remove_file(&holder),
        guarded.remove_dir(res),
        guarded.remove_tree(res),
        // Through a dot-dot part, a link to it, and a relative path.
        guarded.create_new(&climbing).map(drop),
        guarded.create_new(&link.join("x")).map(drop),
        guarded.remove_file(&link.join(HOLDER_FILE)),
        guarded.create_new(Path::new("relative")).map(drop),
    ];
    for (i, result) in refused.iter().enumerate() {
        assert!(result.is_err(), "case {i} was not refused");
    }
    // A tree that holds the reservation loses what lies beside it and keeps the reservation.
    assert!(guarded.remove_tree(&volume).is_err());
    assert_eq!(fs::read(&holder).unwrap(), before);
    assert_eq!(names_in(res).unwrap(), [HOLDER_FILE]);
    assert!(gone(&volume.join("beside")).unwrap());
    assert!(gone(&link).unwrap(), "a link is removed, never followed");
}

#[test]
fn the_owned_helper_publishes_whole_records_beside_the_reservation_and_never_over_one() {
    let scratch = Scratch::new().unwrap();
    let (volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
    let guarded = Owned::refusing(vec![reservation.dir.clone()]);
    let sibling = volume.join(format!("{}x", LOCK_DIRS[0]));
    guarded.create_dir(&sibling).unwrap();
    guarded.publish(&sibling, "record.json", b"{}").unwrap();
    let again = guarded.publish(&sibling, "record.json", b"[]").unwrap_err();
    assert!(again.contains("already exists"), "{again}");
    assert_eq!(fs::read(sibling.join("record.json")).unwrap(), b"{}");
    assert_eq!(names_in(&sibling).unwrap(), ["record.json"]);
    guarded.remove_tree(&sibling).unwrap();
    assert!(gone(&sibling).unwrap());
}

#[test]
fn the_reservation_is_exactly_one_slot_folder_of_the_volume_and_one_line() {
    let volume = Path::new("/Volumes/V");
    let line = || Some(OsString::from("orch pid=1 token=00000000000000aa"));
    let slot = |name: &str| Some(volume.join(name).into_os_string());
    for name in LOCK_DIRS {
        let found = reservation_of(volume, slot(name), line()).unwrap();
        assert_eq!(found.dir, volume.join(name));
    }
    for dir in [
        None,
        slot("other.lock"),
        Some(volume.join(LOCK_DIRS[0]).join(HOLDER_FILE).into_os_string()),
        Some(Path::new("/Volumes/W").join(LOCK_DIRS[0]).into_os_string()),
        Some(OsString::from(LOCK_DIRS[0])),
    ] {
        assert!(
            reservation_of(volume, dir.clone(), line()).is_err(),
            "{dir:?}"
        );
    }
    for bad in [None, Some(""), Some("a\nb"), Some("a\n")] {
        let bad = bad.map(OsString::from);
        assert!(
            reservation_of(volume, slot(LOCK_DIRS[1]), bad.clone()).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn the_holder_file_must_read_exactly_the_line() {
    let scratch = Scratch::new().unwrap();
    let (volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
    check_holder(&reservation).unwrap();
    let other = Reservation {
        line: "orch pid=1 token=00000000000000ab".into(),
        ..reservation.clone()
    };
    assert!(check_holder(&other).is_err());
    let holding = |name: &str, text: &[u8]| {
        let dir = volume.join(name);
        scratch.owned.create_dir(&dir).unwrap();
        if !text.is_empty() {
            scratch.owned.publish(&dir, HOLDER_FILE, text).unwrap();
        }
        Reservation {
            dir,
            line: reservation.line.clone(),
        }
    };
    check_holder(&holding("bare", b"orch pid=1 token=00000000000000aa")).unwrap();
    let doubled = holding("doubled", b"orch pid=1 token=00000000000000aa\n\n");
    assert!(check_holder(&doubled).is_err());
    assert!(check_holder(&holding("empty", b"")).is_err());
    let link = volume.join("link");
    scratch.owned.symlink(&reservation.dir, &link).unwrap();
    assert!(
        check_holder(&Reservation {
            dir: link,
            ..reservation
        })
        .is_err()
    );
}

#[test]
fn a_holder_changed_during_the_run_is_a_reason_and_the_same_holder_is_none() {
    let scratch = Scratch::new().unwrap();
    let (_volume, reservation) = stand_in(&scratch, "orch pid=1 token=00000000000000aa\n");
    let mut reasons = Vec::new();
    recheck_holder(&reservation, &mut reasons);
    assert!(reasons.is_empty(), "{reasons:?}");
    let other = Reservation {
        line: "orch pid=2 token=00000000000000bb".into(),
        ..reservation
    };
    recheck_holder(&other, &mut reasons);
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(reasons[0].contains("changed during the run"), "{reasons:?}");
}

#[test]
fn heavys_reap_record_keeps_an_exit_and_a_signal_apart_with_the_raw_status() {
    let exited = heavy_reap(41, Some(&7), ExitStatus::from_raw(3 << 8));
    assert_eq!(exited["record"], "heavy-reap");
    assert_eq!(exited["heavy_pid"], 41);
    assert_eq!(exited["heavy_start_time"], 7);
    assert_eq!(exited["raw_status"], 3 << 8);
    assert_eq!(exited["exit"], 3);
    assert_eq!(exited["signal"], Value::Null);
    // SIGTERM: a raw wait status of a bare signal number is that signal's end.
    let sigterm = 15;
    let killed = heavy_reap(41, None, ExitStatus::from_raw(sigterm));
    assert_eq!(killed["heavy_start_time"], Value::Null);
    assert_eq!(killed["raw_status"], sigterm);
    assert_eq!(killed["exit"], Value::Null);
    assert_eq!(killed["signal"], sigterm);
}

#[test]
fn a_panic_after_the_evidence_folder_is_made_records_the_outcome_unresolved() {
    let scratch = Scratch::new().unwrap();
    let guard = |name: &str| {
        let evidence = scratch.path.join(name);
        scratch.owned.create_dir(&evidence).unwrap();
        KeepOnPanic {
            owned: scratch.owned.clone(),
            evidence,
            correlation: "0123456789abcdef".into(),
        }
    };
    let kept = guard("panicked");
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _kept = kept;
        panic!("the case fails on purpose");
    }));
    assert!(panicked.is_err());
    let path = scratch.path.join("panicked").join(OUTCOME);
    let outcome: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(outcome["outcome"], "unresolved");
    assert_eq!(outcome["correlation"], "0123456789abcdef");
    // Control: a guard dropped with no panic records nothing.
    drop(guard("passed"));
    assert!(gone(&scratch.path.join("passed").join(OUTCOME)).unwrap());
}

#[test]
fn the_evidence_folder_is_named_by_the_first_16_hex_digits_of_the_lines_digest() {
    assert_eq!(correlation("abc"), "ba7816bf8f01cfea");
    assert_eq!(correlation("abc").len(), 16);
    assert_ne!(correlation("abc"), correlation("abd"));
}

#[test]
fn child_records_account_for_every_child_only_when_each_start_has_its_clean_reap() {
    let scratch = Scratch::new().unwrap();
    let dir = &scratch.path;
    let correlation = "0123456789abcdef";
    let mut n = 0;
    let mut publish = |kind: &str, what: &str, pid: i64, extra: Value| {
        n += 1;
        publish_child(&scratch.owned, dir, n, kind, what, pid, extra);
    };
    let whats = [
        r#"/tc/bin/rustc ["--print", "sysroot"]"#.to_string(),
        r#"/tc/bin/rustc ["-vV"]"#.to_string(),
        r#"/tc/bin/cargo ["-V"]"#.to_string(),
        LOCKFILE.to_string(),
        "r1".to_string(),
    ];
    for (i, what) in whats.iter().enumerate() {
        let pid = 100 + i as i64;
        publish("start", what, pid, json!({}));
        publish("reap", what, pid, json!({ "exit": 0, "group_empty": true }));
    }
    let open = check_receipts(dir, correlation, Some("r1"));
    assert!(open.is_empty(), "{open:?}");
    assert!(!check_receipts(dir, "fedcba9876543210", Some("r1")).is_empty());
    assert!(!check_receipts(dir, correlation, Some("r2")).is_empty());
    publish("start", "r1", 200, json!({}));
    let open = check_receipts(dir, correlation, Some("r1"));
    assert!(
        open.iter()
            .any(|why| why.contains("pid 200") && why.contains("no reap")),
        "{open:?}"
    );
    publish(
        "reap",
        "r1",
        200,
        json!({ "exit": 0, "group_empty": false }),
    );
    let open = check_receipts(dir, correlation, Some("r1"));
    assert!(
        open.iter()
            .any(|why| why.contains("pid 200") && why.contains("not empty")),
        "{open:?}"
    );
}

/// Publishes the child record number `n` of `kind` for `what` with `pid` in `dir`, as the demo
/// names and fills it, with `extra` added.
fn publish_child(
    owned: &Owned,
    dir: &Path,
    n: usize,
    kind: &str,
    what: &str,
    pid: i64,
    extra: Value,
) {
    let mut body = json!({
        "record": format!("child-{kind}"),
        "correlation": "0123456789abcdef",
        "what": what,
        "pid": pid,
        "pgid": pid,
        "start_time": 1_800_000_000_000_000_u64 + pid as u64,
    });
    if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
        body.extend(extra.clone());
    }
    let name = format!("child-{n:04}-{kind}.json");
    owned
        .publish(dir, &name, &serde_json::to_vec(&body).unwrap())
        .unwrap();
}

/// A new folder `name` in `scratch` with a start and a reap of every child the demo runs: each
/// reap an exit 0 with its group empty, but the build `r1`'s, which is `build_reap`. Gives the
/// folder and the next record number.
fn every_child(scratch: &Scratch, name: &str, build_reap: Value) -> (PathBuf, usize) {
    let dir = scratch.path.join(name);
    scratch.owned.create_dir(&dir).unwrap();
    let whats = [
        r#"/tc/bin/rustc ["--print", "sysroot"]"#,
        r#"/tc/bin/rustc ["-vV"]"#,
        r#"/tc/bin/cargo ["-V"]"#,
        LOCKFILE,
        "r1",
    ];
    let mut n = 0;
    for (i, what) in whats.iter().enumerate() {
        let pid = 100 + i as i64;
        let reap = if *what == "r1" {
            build_reap.clone()
        } else {
            json!({ "exit": 0, "group_empty": true })
        };
        n += 1;
        publish_child(&scratch.owned, &dir, n, "start", what, pid, json!({}));
        n += 1;
        publish_child(&scratch.owned, &dir, n, "reap", what, pid, reap);
    }
    (dir, n + 1)
}

#[test]
fn a_reap_with_a_non_zero_exit_a_null_group_or_no_start_leaves_the_children_unresolved() {
    let scratch = Scratch::new().unwrap();
    let correlation = "0123456789abcdef";
    let clean = json!({ "exit": 0, "group_empty": true });
    // Control: every child with its clean reap is accounted for.
    let (dir, _) = every_child(&scratch, "control", clean.clone());
    let open = check_receipts(&dir, correlation, Some("r1"));
    assert!(open.is_empty(), "{open:?}");

    let (dir, _) = every_child(
        &scratch,
        "non-zero",
        json!({ "exit": 101, "group_empty": true }),
    );
    let open = check_receipts(&dir, correlation, Some("r1"));
    assert!(
        open.iter()
            .any(|why| why.contains("r1 pid 104") && why.contains("exit 101")),
        "{open:?}"
    );

    let (dir, _) = every_child(
        &scratch,
        "null-group",
        json!({ "exit": 0, "group_empty": null }),
    );
    let open = check_receipts(&dir, correlation, Some("r1"));
    assert!(
        open.iter()
            .any(|why| why.contains("r1 pid 104") && why.contains("gives null")),
        "{open:?}"
    );

    let (dir, n) = every_child(&scratch, "no-start", clean.clone());
    publish_child(&scratch.owned, &dir, n, "reap", "r1", 300, clean);
    let open = check_receipts(&dir, correlation, Some("r1"));
    assert!(
        open.iter()
            .any(|why| why.contains("pid 300") && why.contains("no start")),
        "{open:?}"
    );
}
