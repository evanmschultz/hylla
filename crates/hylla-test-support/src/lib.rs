//! Shared test substrate for the `Storage` port and its adapter crate.
//!
//! `Storage` is a trait-as-port (a planned seam); the shipped adapter is
//! embedded SQLite (`hylla-storage-sqlite`, in-process, Docker-free).
//! Rather than the adapter crate hand-rolling its own assertions for
//! atomicity/no-silent-caps/versioning, this crate holds ONE executable
//! [`contract::storage_contract_suite`] the adapter runs against its own real
//! backend — proving the port contract by construction and keeping any future
//! adapter honest to the same behavior. It also holds the real-data fixture
//! builders the suite (and adapter tests) share.
//!
//! Per the workspace test policy, nothing here is a behavioral mock of the
//! adapter: the fixtures are real (if minimal) domain values, and the suite
//! runs against the real adapter (`hylla-storage-sqlite/tests/contract.rs`).

#[cfg(feature = "apns")]
pub mod apns_server;
pub mod apns_tls;
pub mod board_format;
pub mod contract;
pub mod daemon_fixture;
pub mod data_compare;
pub mod dev_route;
pub mod file_modes;
pub mod fixture_server;
pub mod fixtures;
pub mod floor;
pub mod gate_probe;
pub mod lock;
pub mod pdf;
pub mod pdfium;
pub mod rows;
pub mod sqlite_fault;
pub mod tmp_leak;
pub mod warm_up;

pub use contract::storage_contract_suite;
pub use fixtures::embed_content_rows;
pub use floor::vouching_the_stub;
pub use hylla_config::source_root::test_package_dir_str;
pub use lock::shipped_lock_policy;
pub use warm_up::warm_up;

/// Build `scripted_enrichment_agent` and return its path.
///
/// Cargo defines `CARGO_BIN_EXE_*` only for a package's OWN integration tests, and it does not
/// build another package's binaries at all — so a test in another crate has no way to reach the
/// agent. Building it here is the only route.
///
/// Where cargo built the tests in this build folder, cargo is asked on the first call in each test
/// process, and it builds the agent in a build folder of its own, [`stand_ins_target_dir`]: the
/// test build and this ask build the package with different resolved dependency features, and in
/// one folder each would link its copy over the other's, and the ask would wait on the test
/// build's lock. Cargo
/// alone decides whether the agent is fresh: it rebuilds only when an input
/// changed (the agent's source, the dependencies it links, the toolchain, the
/// profile). A file-time check of the source alone would serve a stale agent after any other input
/// changed, and a restored build cache makes old files look new; a stale agent hides a change from
/// the test that exists to catch it. The path returned is a copy of cargo's output named by its
/// bytes, which no later ask writes again, made while the ask holds a lock the test processes
/// share ([`ask_and_serve`]). Later calls in the same process reuse that answer; nextest runs each
/// test in its own process, so there each such test asks once.
///
/// Where the run's programs come prebuilt (`hylla_config::test_programs_env`), as in a run from
/// a nextest archive, which holds the agent beside the test programs but no cargo build state,
/// cargo is never started: the agent is used as it is.
///
/// `reference_bin` is any `CARGO_BIN_EXE_*` path from the calling crate; the profile directory it
/// sits in names the build folder and the profile the agent is built for.
///
/// # Panics
/// If cargo cannot be run, the build fails, the reference path has no profile directory, or the
/// programs come prebuilt and the agent is not among them — every one of which would otherwise
/// surface as a missing-program spawn error much later.
#[must_use]
pub fn build_scripted_enrichment_agent(reference_bin: &std::path::Path) -> std::path::PathBuf {
    build_bin(reference_bin, SCRIPTED_ENRICHMENT_AGENT)
}

/// Build `scripted_node_agent` and return its path, on the same terms as
/// [`build_scripted_enrichment_agent`].
///
/// # Panics
/// As [`build_scripted_enrichment_agent`].
#[must_use]
pub fn build_scripted_node_agent(reference_bin: &std::path::Path) -> std::path::PathBuf {
    build_bin(reference_bin, SCRIPTED_NODE_AGENT)
}

/// Build `recording_lsp_server` for the calling test binary's build and return its path, on the same
/// terms as [`build_scripted_enrichment_agent`]: a language server stand-in that records the
/// `initialize` params it is sent.
///
/// # Panics
/// As [`build_scripted_enrichment_agent`] or [`test_profile_dir`].
#[must_use]
pub fn build_recording_lsp_server() -> std::path::PathBuf {
    build_in(&own_profile_dir(), RECORDING_LSP_SERVER)
}

/// Build `refusing_board_mcp` for the calling test binary's build and return its path, on the same
/// terms as [`build_recording_lsp_server`]: an MCP server stand-in whose board refuses a read.
///
/// # Panics
/// As [`build_recording_lsp_server`].
#[must_use]
pub fn build_refusing_board_mcp() -> std::path::PathBuf {
    build_in(&own_profile_dir(), REFUSING_BOARD_MCP)
}

const SCRIPTED_ENRICHMENT_AGENT: &str = "scripted_enrichment_agent";
const SCRIPTED_NODE_AGENT: &str = "scripted_node_agent";
const RECORDING_LSP_SERVER: &str = "recording_lsp_server";
const REFUSING_BOARD_MCP: &str = "refusing_board_mcp";

/// Every stand-in program the `build_*` functions above build, by binary name. A job whose tests
/// cargo builds runs `cargo xtask stand-ins` first, which builds each of these with
/// [`cargo_build_args`], so the first test that starts one finds cargo's answer ready and compiles
/// nothing inside its time limit. A test in xtask holds its copy of this list and of those
/// arguments equal to these.
pub const STAND_INS: [&str; 4] = [
    SCRIPTED_ENRICHMENT_AGENT,
    SCRIPTED_NODE_AGENT,
    RECORDING_LSP_SERVER,
    REFUSING_BOARD_MCP,
];

/// Find the Cargo profile of a test without a `CARGO_BIN_EXE_*` reference.
/// A relocated nextest archive retains the path but not Cargo's lock files.
///
/// # Panics
/// If the executable is outside both known Cargo layouts.
#[must_use]
pub fn test_profile_dir(exe: &std::path::Path) -> &std::path::Path {
    for profile in exe.ancestors().filter(|dir| dir.file_name().is_some()) {
        let relative = exe.strip_prefix(profile).expect("ancestor of the test");
        match relative.iter().collect::<Vec<_>>().as_slice() {
            [deps, _] if *deps == "deps" => return profile,
            [build, _, hash, out, _]
                if *build == "build"
                    && *out == "out"
                    && hash.len() == 16
                    && hash.as_encoded_bytes().iter().all(u8::is_ascii_hexdigit) =>
            {
                return profile;
            }
            _ => {}
        }
    }
    panic!(
        "cannot locate the Cargo profile of test executable {}",
        exe.display()
    );
}

fn own_profile_dir() -> std::path::PathBuf {
    test_profile_dir(&std::env::current_exe().expect("this test binary")).to_owned()
}

fn build_bin(reference_bin: &std::path::Path, name: &str) -> std::path::PathBuf {
    let profile_dir = reference_bin
        .parent()
        .unwrap_or_else(|| panic!("{reference_bin:?} has no profile directory"));
    build_in(profile_dir, name)
}

fn build_in(profile_dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let archived = profile_dir.join(name);
    let prebuilt = hylla_config::test_programs_env::test_programs_prebuilt();
    let (program, target_dir, folder) =
        match how_to_get(prebuilt, profile_dir, name, archived.is_file()) {
            Ok(Get::AsItIs(program)) => return program,
            Ok(Get::AskCargo {
                program,
                target_dir,
                folder,
            }) => (program, target_dir, folder),
            Err(why) => panic!("{why}"),
        };

    static SERVED: std::sync::Mutex<
        std::collections::BTreeMap<std::path::PathBuf, std::path::PathBuf>,
    > = std::sync::Mutex::new(std::collections::BTreeMap::new());
    build_once(&SERVED, &program, || {
        let manifest = hylla_config::source_root::active_workspace_root()
            .expect("scripted agent requires an active Hylla workspace")
            .join("crates/hylla-stand-ins/Cargo.toml");
        let args = cargo_build_args(&manifest, name, &target_dir, &folder);
        let profile = program
            .parent()
            .unwrap_or_else(|| panic!("{} has no profile folder", program.display()));
        ask_and_serve(profile, name, std::time::SystemTime::now(), || {
            let status = std::process::Command::new(env!("CARGO"))
                .args(&args)
                .status()
                .unwrap_or_else(|e| panic!("run cargo build for {name}: {e}"));
            assert!(status.success(), "building {name} failed");
        })
        .unwrap_or_else(|e| panic!("serve a copy of {name} in {}: {e}", profile.display()))
    })
}

/// The folder, inside a test build's target directory, that cargo builds the stand-ins in when a
/// test asks for one: a build folder of their own, with its own lock and its own
/// `<profile>/<program>` paths.
pub const STAND_INS_DIR: &str = "stand-ins";

/// The build folder of the stand-ins asked for by the tests built in `target_dir`.
#[must_use]
pub fn stand_ins_target_dir(target_dir: &std::path::Path) -> std::path::PathBuf {
    target_dir.join(STAND_INS_DIR)
}

/// The lock file in a stand-ins profile folder. Every test process that asks cargo for a stand-in
/// of that folder holds it across the ask and the copy it is served: on macOS cargo copies the
/// program into `<profile>/<program>` on every ask, fresh or not, so without it one process could
/// start that path while another's ask has it removed or half written.
const SERVE_LOCK: &str = ".stand-ins.lock";

/// The lock file of the stand-ins profile folder `profile`.
fn serve_lock_path(profile: &std::path::Path) -> std::path::PathBuf {
    profile.join(SERVE_LOCK)
}

/// How long a served copy that no ask has served stays. A test may still run an older copy; on
/// unix removing a running program leaves it running, so only a test that holds a path a whole
/// day before it starts it could miss its copy.
const KEEP_UNSERVED: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Asks cargo for the stand-in `name` (`ask`) under the lock of its profile folder `profile`,
/// and returns a copy of cargo's output that is never written again: `<name>-<hash of its
/// bytes>` beside it ([`serve_copy`]). Still under the lock, it removes the copies of `name` no
/// ask served for [`KEEP_UNSERVED`] and any temporary file a stopped copy left ([`sweep`]).
fn ask_and_serve(
    profile: &std::path::Path,
    name: &str,
    now: std::time::SystemTime,
    ask: impl FnOnce(),
) -> std::io::Result<std::path::PathBuf> {
    std::fs::create_dir_all(profile)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(serve_lock_path(profile))?;
    lock.lock()?;
    ask();
    let served = serve_copy(profile, name, now)?;
    sweep(profile, name, &served, now);
    Ok(served)
}

/// The name of the served copy of the stand-in `name` whose bytes hash to `hash`.
fn served_name(name: &str, hash: u64) -> String {
    format!("{name}-{hash:016x}")
}

/// FNV-1a, 64 bits: a hash that names a served copy by its bytes, the same in every build.
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Copies cargo's output `<profile>/<name>`, with its permissions, to its served name, through a
/// temporary file renamed into place, and returns that path. A copy of the same bytes that is
/// there already is kept, and its write time is set to `now`, so [`sweep`] counts its age from
/// the last ask that served it. The caller holds the folder's lock.
fn serve_copy(
    profile: &std::path::Path,
    name: &str,
    now: std::time::SystemTime,
) -> std::io::Result<std::path::PathBuf> {
    let built = profile.join(name);
    let bytes = std::fs::read(&built)?;
    let served = profile.join(served_name(name, fnv1a64(&bytes)));
    if served.is_file() {
        // Read-only: Linux refuses to open a running program for writing.
        std::fs::File::open(&served)?.set_modified(now)?;
        return Ok(served);
    }
    let temp = profile.join(format!(".{name}-{}.tmp", std::process::id()));
    std::fs::write(&temp, &bytes)?;
    std::fs::set_permissions(&temp, std::fs::metadata(&built)?.permissions())?;
    std::fs::File::open(&temp)?.set_modified(now)?;
    std::fs::rename(&temp, &served)?;
    Ok(served)
}

/// Whether `file` is a served copy of the stand-in `name`: `<name>-<16 lowercase hex digits>`.
fn is_served_copy(file: &str, name: &str) -> bool {
    file.strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|hash| {
            hash.len() == 16
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

/// Whether `file` is a temporary file [`serve_copy`] writes for `name`: `.<name>-<process id>.tmp`.
fn is_temp_copy(file: &str, name: &str) -> bool {
    file.strip_prefix('.')
        .and_then(|rest| rest.strip_prefix(name))
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(|rest| rest.strip_suffix(".tmp"))
        .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()))
}

/// Removes from `profile` every served copy of `name` but `served` that no ask served for
/// [`KEEP_UNSERVED`] before `now`, and every temporary copy of `name`: under the folder's lock
/// no copy is being written, so a temporary file is one a stopped process left. A file it cannot
/// read or remove stays for the next ask to try.
fn sweep(
    profile: &std::path::Path,
    name: &str,
    served: &std::path::Path,
    now: std::time::SystemTime,
) {
    let Ok(entries) = std::fs::read_dir(profile) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file = entry.file_name();
        let Some(file) = file.to_str() else {
            continue;
        };
        let old = || {
            entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|written| {
                    now.duration_since(written)
                        .is_ok_and(|age| age > KEEP_UNSERVED)
                })
        };
        let gone =
            is_temp_copy(file, name) || (path != served && is_served_copy(file, name) && old());
        if gone {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// How a stand-in program is got.
#[derive(Debug, PartialEq, Eq)]
enum Get {
    /// The run's programs come prebuilt: the program, beside the test programs, is used as it is,
    /// and nothing is compiled.
    AsItIs(std::path::PathBuf),
    /// Cargo built the tests here, so cargo builds `program` in the stand-ins' own build folder
    /// for the test build in `target_dir`, in the profile folder `folder`, and decides whether
    /// it is rebuilt.
    AskCargo {
        program: std::path::PathBuf,
        target_dir: std::path::PathBuf,
        folder: String,
    },
}

/// How the stand-in `name` is got for a test program in `profile_dir`, where `present` says
/// whether `name` sits beside it, or the one sentence that fails the test: the run's programs
/// come prebuilt and `name` is not among them, or `profile_dir` is no `<target>/<profile>`.
fn how_to_get(
    prebuilt: bool,
    profile_dir: &std::path::Path,
    name: &str,
    present: bool,
) -> Result<Get, String> {
    let archived = profile_dir.join(name);
    match (prebuilt, present) {
        (true, true) => return Ok(Get::AsItIs(archived)),
        (true, false) => {
            return Err(format!(
                "{} is set, so this run compiles nothing, but {} is not there: the build that \
                 made this run's test programs did not build it",
                hylla_config::test_programs_env::TEST_PROGRAMS_PREBUILT_VAR,
                archived.display()
            ));
        }
        (false, _) => {}
    }
    let target_dir = profile_dir
        .parent()
        .filter(|t| !t.as_os_str().is_empty())
        .ok_or_else(|| format!("{} has no target directory", profile_dir.display()))?;
    let folder = profile_dir
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| format!("{} has no profile folder name", profile_dir.display()))?;
    Ok(Get::AskCargo {
        program: stand_ins_target_dir(target_dir).join(folder).join(name),
        target_dir: target_dir.to_path_buf(),
        folder: folder.to_owned(),
    })
}

/// The cargo profile whose output lands in the profile folder `folder`. A test build (`cargo
/// test`, nextest) builds every target, its binaries too, with the `test` profile, whose output
/// is `debug`; asking for that profile lets cargo reuse what the test build made. Every other
/// profile's folder carries its own name.
fn cargo_profile(folder: &str) -> &str {
    match folder {
        "debug" => "test",
        other => other,
    }
}

/// The served copy of `program` an earlier call in this process got, else `build`'s, which is
/// kept for the later calls. The lock is held across the build, so two threads never ask cargo for
/// the same program at once. A build that panicked records nothing, so the next call asks cargo
/// again.
fn build_once(
    built: &std::sync::Mutex<std::collections::BTreeMap<std::path::PathBuf, std::path::PathBuf>>,
    program: &std::path::Path,
    build: impl FnOnce() -> std::path::PathBuf,
) -> std::path::PathBuf {
    let mut built = built
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(served) = built.get(program) {
        return served.clone();
    }
    let served = build();
    built.insert(program.to_path_buf(), served.clone());
    served
}

/// The `cargo build` arguments that put `name` into the profile folder `folder` of the stand-ins'
/// own build folder for the test build in `target_dir` ([`stand_ins_target_dir`]), from the lock
/// file as it is: the build a test asks cargo for, and the one `cargo xtask stand-ins` runs
/// before the tests ([`STAND_INS`]).
#[must_use]
pub fn cargo_build_args(
    manifest: &std::path::Path,
    name: &str,
    target_dir: &std::path::Path,
    folder: &str,
) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> =
        vec!["build".into(), "--locked".into(), "--manifest-path".into()];
    args.push(manifest.into());
    args.extend(["--bin".into(), name.into(), "--target-dir".into()]);
    args.push(stand_ins_target_dir(target_dir).into());
    args.extend(["--profile".into(), cargo_profile(folder).into()]);
    args
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::{Duration, SystemTime};

    use super::{
        Get, KEEP_UNSERVED, ask_and_serve, build_once, cargo_build_args, fnv1a64, how_to_get,
        is_served_copy, is_temp_copy, serve_lock_path, served_name,
    };

    #[test]
    fn a_relocated_test_keeps_its_profile_in_either_layout() {
        for (exe, profile) in [
            ("archive/target/debug/deps/test-abc", "archive/target/debug"),
            (
                "target/triple/debugging/build/pkg/0123456789abcdef/out/test",
                "target/triple/debugging",
            ),
        ] {
            assert_eq!(
                super::test_profile_dir(Path::new(exe)),
                Path::new(profile),
                "{exe}"
            );
        }
    }

    #[test]
    fn an_unknown_layout_names_the_test_instead_of_guessing() {
        for hash in ["not-a-hash", "abcd", "0123456789abcdeg"] {
            let exe = format!("target/debug/build/pkg/{hash}/out/test");
            let error = std::panic::catch_unwind(|| super::test_profile_dir(Path::new(&exe)))
                .expect_err(&exe);
            let message = error.downcast_ref::<String>().expect("path diagnostic");
            assert!(message.contains(&exe), "{exe}: {message}");
        }
    }

    #[test]
    fn the_cargo_arguments_follow_the_profile_folder() {
        let cases = [
            (
                "a test build's folder is the test profile's",
                "/t",
                "debug",
                "/t/stand-ins",
                "test",
            ),
            ("release", "/t", "release", "/t/stand-ins", "release"),
            (
                "a custom profile builds in its own folder",
                "/t",
                "debugging",
                "/t/stand-ins",
                "debugging",
            ),
            (
                "a Tauri crate's build folder gets its own stand-ins folder",
                "/t-tauri",
                "debug",
                "/t-tauri/stand-ins",
                "test",
            ),
        ];
        for (case, target, folder, stand_ins, profile) in cases {
            let args = cargo_build_args(
                Path::new("/w/Cargo.toml"),
                "scripted_node_agent",
                Path::new(target),
                folder,
            );
            let expected = [
                "build",
                "--locked",
                "--manifest-path",
                "/w/Cargo.toml",
                "--bin",
                "scripted_node_agent",
                "--target-dir",
                stand_ins,
                "--profile",
                profile,
            ];
            assert_eq!(args, expected, "{case}");
        }
    }

    /// Each stand-in is a binary of hylla-stand-ins, so `cargo build --bin` of it there builds it.
    #[test]
    fn every_stand_in_is_a_binary_of_hylla_stand_ins() {
        let bins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hylla-stand-ins/src/bin");
        for name in super::STAND_INS {
            assert!(
                bins.join(format!("{name}.rs")).is_file(),
                "{name} is no binary of hylla-stand-ins"
            );
        }
    }

    #[test]
    fn a_prebuilt_run_never_asks_cargo() {
        let ask = |program: &str, target: &str, folder: &str| {
            Ok(Get::AskCargo {
                program: program.into(),
                target_dir: target.into(),
                folder: folder.to_owned(),
            })
        };
        let cases = [
            (
                "built here, present: cargo decides, in the stand-ins' own folder",
                false,
                "/t/debug",
                true,
                ask("/t/stand-ins/debug/a", "/t", "debug"),
            ),
            (
                "built here, missing: cargo builds it there",
                false,
                "/t/debug",
                false,
                ask("/t/stand-ins/debug/a", "/t", "debug"),
            ),
            (
                "a custom profile's tests: its own profile folder there",
                false,
                "/t/debugging",
                true,
                ask("/t/stand-ins/debugging/a", "/t", "debugging"),
            ),
            (
                "a Tauri crate's tests: the stand-ins folder of its own build folder",
                false,
                "/t-tauri/debug",
                false,
                ask("/t-tauri/stand-ins/debug/a", "/t-tauri", "debug"),
            ),
            (
                "prebuilt and present: used as it is, beside the test programs",
                true,
                "/t/debug",
                true,
                Ok(Get::AsItIs("/t/debug/a".into())),
            ),
            (
                "prebuilt and missing: the test fails",
                true,
                "/t/debug",
                false,
                Err("/t/debug/a is not there"),
            ),
            (
                "built here, but no target directory: the test fails",
                false,
                "debug",
                false,
                Err("debug has no target directory"),
            ),
        ];
        for (case, prebuilt, profile_dir, present, expected) in cases {
            let got = how_to_get(prebuilt, Path::new(profile_dir), "a", present);
            match (got, expected) {
                (Ok(got), Ok(want)) => assert_eq!(got, want, "{case}"),
                (Err(said), Err(want)) => {
                    assert!(said.contains(want), "{case}: {said}");
                    if prebuilt {
                        assert!(
                            said.contains("TEST_PROGRAMS_PREBUILT is set"),
                            "{case}: {said}"
                        );
                    }
                }
                (got, _) => panic!("{case}: {got:?}"),
            }
        }
    }

    #[test]
    fn cargo_is_asked_once_per_program_in_a_process() {
        let built = Mutex::new(BTreeMap::new());
        let calls = Mutex::new(Vec::new());
        let asks: [(&str, &str, &[&str]); 3] = [
            ("the first call builds", "/t/debug/a", &["a"]),
            (
                "a second call for the same program asks nothing",
                "/t/debug/a",
                &["a"],
            ),
            (
                "another program builds on its own",
                "/t/debug/b",
                &["a", "b"],
            ),
        ];
        for (case, program, expected) in asks {
            let served = build_once(&built, Path::new(program), || {
                calls
                    .lock()
                    .unwrap()
                    .push(program.rsplit('/').next().unwrap());
                PathBuf::from(format!("{program}-served"))
            });
            assert_eq!(*calls.lock().unwrap(), expected, "{case}");
            assert_eq!(served, PathBuf::from(format!("{program}-served")), "{case}");
        }
    }

    #[test]
    fn a_build_that_panicked_is_asked_again() {
        let built = Mutex::new(BTreeMap::new());
        let program = Path::new("/t/debug/a");
        let failed =
            std::panic::catch_unwind(|| build_once(&built, program, || panic!("no cargo")));
        assert!(failed.is_err());
        let mut asked = false;
        build_once(&built, program, || {
            asked = true;
            program.to_path_buf()
        });
        assert!(asked, "the next call asks cargo again");
    }

    #[test]
    fn each_profile_folder_has_its_own_lock_file() {
        let cases = [
            ("/t/stand-ins/debug", "/t/stand-ins/debug/.stand-ins.lock"),
            (
                "/t/stand-ins/release",
                "/t/stand-ins/release/.stand-ins.lock",
            ),
            (
                "/t-tauri/stand-ins/debug",
                "/t-tauri/stand-ins/debug/.stand-ins.lock",
            ),
        ];
        for (profile, lock) in cases {
            assert_eq!(
                serve_lock_path(Path::new(profile)),
                Path::new(lock),
                "{profile}"
            );
        }
    }

    /// The name of a served copy is the stand-in's and FNV-1a of its bytes, checked against the
    /// published FNV-1a 64 test values; the sweep knows its own names and no other.
    #[test]
    fn a_served_copy_is_named_by_its_bytes() {
        let cases: [(&str, &[u8], &str); 3] = [
            ("no bytes", b"", "scripted_node_agent-cbf29ce484222325"),
            ("one byte", b"a", "scripted_node_agent-af63dc4c8601ec8c"),
            (
                "six bytes",
                b"foobar",
                "scripted_node_agent-85944171f73967e8",
            ),
        ];
        for (case, bytes, want) in cases {
            let got = served_name("scripted_node_agent", fnv1a64(bytes));
            assert_eq!(got, want, "{case}");
            assert!(is_served_copy(&got, "scripted_node_agent"), "{case}");
        }
        let names = [
            ("a served copy", "a-0123456789abcdef", true, false),
            ("cargo's own output", "a", false, false),
            ("cargo's dependency file", "a.d", false, false),
            (
                "another stand-in's copy",
                "ab-0123456789abcdef",
                false,
                false,
            ),
            ("a short hash", "a-0123456789abcde", false, false),
            ("an upper-case hash", "a-0123456789ABCDEF", false, false),
            ("a temporary copy", ".a-4242.tmp", false, true),
            (
                "another stand-in's temporary copy",
                ".ab-4242.tmp",
                false,
                false,
            ),
            ("the lock file", ".stand-ins.lock", false, false),
        ];
        for (case, file, served, temp) in names {
            assert_eq!(is_served_copy(file, "a"), served, "{case}");
            assert_eq!(is_temp_copy(file, "a"), temp, "{case}");
        }
    }

    /// Writes `bytes` to `path` as cargo's copy does: the old file removed, the new one written in
    /// two parts, so a reader between the parts sees half a program.
    fn rewrite_like_cargo(path: &Path, bytes: &[u8]) {
        use std::io::Write as _;
        let _ = std::fs::remove_file(path);
        let mut file = std::fs::File::create(path).unwrap();
        let (head, tail) = bytes.split_at(bytes.len() / 2);
        file.write_all(head).unwrap();
        file.flush().unwrap();
        file.write_all(tail).unwrap();
    }

    /// The same bytes are served at the same path however often cargo rewrites its output; new
    /// bytes get a new path, and the old path keeps its old bytes.
    #[test]
    fn a_served_copy_is_never_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path();
        let built = profile.join("a");
        let now = SystemTime::now();
        rewrite_like_cargo(&built, b"first build");
        let first = ask_and_serve(profile, "a", now, || {}).unwrap();
        let again = ask_and_serve(profile, "a", now, || {
            rewrite_like_cargo(&built, b"first build")
        })
        .unwrap();
        assert_eq!(again, first, "the same bytes: the same path");
        let second = ask_and_serve(profile, "a", now, || {
            rewrite_like_cargo(&built, b"second build")
        })
        .unwrap();
        assert_ne!(second, first, "new bytes: a new path");
        assert_eq!(std::fs::read(&first).unwrap(), b"first build");
        assert_eq!(std::fs::read(&second).unwrap(), b"second build");
    }

    /// The served copy keeps the permissions of cargo's output, its execute bits above all.
    #[cfg(unix)]
    #[test]
    fn a_served_copy_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let cases = [
            ("everyone may run it", 0o755),
            ("only its owner may", 0o700),
        ];
        for (case, mode) in cases {
            let dir = tempfile::tempdir().unwrap();
            let built = dir.path().join("a");
            std::fs::write(&built, case).unwrap();
            std::fs::set_permissions(&built, std::fs::Permissions::from_mode(mode)).unwrap();
            let served = ask_and_serve(dir.path(), "a", SystemTime::now(), || {}).unwrap();
            let got = std::fs::metadata(&served).unwrap().permissions().mode() & 0o777;
            assert_eq!(got, mode, "{case}");
        }
    }

    /// Asks that each open the lock file on their own, as test processes do, while each ask
    /// rewrites cargo's output the way cargo does on macOS: every ask is served the same path, and
    /// a reader of that path never sees other bytes.
    #[test]
    fn asks_side_by_side_are_served_one_unchanging_copy() {
        const ASKERS: usize = 4;
        const ASKS: usize = 50;
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path();
        let built = profile.join("a");
        let bytes: Vec<u8> = (0..64 * 1024_u32)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        rewrite_like_cargo(&built, &bytes);
        let now = SystemTime::now();
        let served = ask_and_serve(profile, "a", now, || {}).unwrap();
        let done = std::sync::atomic::AtomicBool::new(false);
        let start = std::sync::Barrier::new(ASKERS + 1);
        std::thread::scope(|s| {
            let askers: Vec<_> = (0..ASKERS)
                .map(|_| {
                    s.spawn(|| {
                        start.wait();
                        for _ in 0..ASKS {
                            let got = ask_and_serve(profile, "a", now, || {
                                rewrite_like_cargo(&built, &bytes);
                            })
                            .unwrap();
                            assert_eq!(got, served);
                        }
                    })
                })
                .collect();
            let reader = s.spawn(|| {
                start.wait();
                let mut reads = 0_usize;
                while !done.load(std::sync::atomic::Ordering::Acquire) || reads == 0 {
                    assert!(std::fs::read(&served).unwrap() == bytes, "read {reads}");
                    reads += 1;
                }
            });
            for asker in askers {
                asker.join().unwrap();
            }
            done.store(true, std::sync::atomic::Ordering::Release);
            reader.join().unwrap();
        });
    }

    /// Under the lock, the copies of the stand-in no ask served for a day go, and so does a
    /// temporary copy; the copy served now, a newer one, cargo's output and other files stay.
    #[test]
    fn an_ask_removes_old_copies_of_its_stand_in() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path();
        let now = SystemTime::now();
        let day_and_more = KEEP_UNSERVED + Duration::from_secs(60);
        std::fs::write(profile.join("a"), b"now").unwrap();
        let served_now = profile.join(served_name("a", fnv1a64(b"now")));
        let files = [
            (
                "the copy served now, written long ago",
                served_now.clone(),
                day_and_more,
                true,
            ),
            (
                "an older copy",
                profile.join("a-0000000000000001"),
                day_and_more,
                false,
            ),
            (
                "a copy served an hour ago",
                profile.join("a-0000000000000002"),
                Duration::from_secs(3600),
                true,
            ),
            (
                "a temporary copy a stopped ask left",
                profile.join(".a-4242.tmp"),
                Duration::ZERO,
                false,
            ),
            (
                "another stand-in's old copy",
                profile.join("b-0000000000000001"),
                day_and_more,
                true,
            ),
            (
                "cargo's dependency file",
                profile.join("a.d"),
                day_and_more,
                true,
            ),
        ];
        for (_, path, age, _) in &files {
            std::fs::write(path, b"now").unwrap();
            std::fs::File::open(path)
                .unwrap()
                .set_modified(now - *age)
                .unwrap();
        }
        let served = ask_and_serve(profile, "a", now, || {}).unwrap();
        assert_eq!(served, served_now);
        for (case, path, _, kept) in files {
            assert_eq!(path.exists(), kept, "{case}");
        }
        assert!(profile.join("a").exists(), "cargo's output stays");
    }
}
