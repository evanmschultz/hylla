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
/// build a dependency package's binaries at all — so a test in another crate has no way to reach
/// this one's agent. Building it here is the only route.
///
/// Where cargo built the tests in this build folder, cargo is asked on the first call in each test
/// process, and it builds the agent in a build folder of its own, [`stand_ins_target_dir`]: the
/// test build and this ask build the package with different features, and in one folder each
/// would link its copy over the other's, and the ask would wait on the test build's lock. Cargo
/// alone decides whether the agent is fresh: it rebuilds only when an input
/// changed (the agent's source, the library and the dependencies it links, the toolchain, the
/// profile). A file-time check of the source alone would serve a stale agent after any other input
/// changed, and a restored build cache makes old files look new; a stale agent hides a change from
/// the test that exists to catch it. Later calls in the same process reuse that answer; nextest
/// runs each test in its own process, so there each such test asks once.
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
/// As [`build_scripted_enrichment_agent`], or when this test binary does not sit in
/// `<profile>/deps`.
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

/// The profile directory of the running test binary, which cargo puts in `<profile>/deps`; for
/// a crate whose tests have no `CARGO_BIN_EXE_*` to name it by.
fn own_profile_dir() -> std::path::PathBuf {
    let me = std::env::current_exe().expect("this test binary");
    me.parent()
        .and_then(std::path::Path::parent)
        .unwrap_or_else(|| panic!("{me:?} does not sit in <profile>/deps"))
        .to_path_buf()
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

    static BUILT: std::sync::Mutex<std::collections::BTreeSet<std::path::PathBuf>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    build_once(&BUILT, &program, || {
        let manifest = hylla_config::source_root::active_workspace_root()
            .expect("scripted agent requires an active Hylla workspace")
            .join("crates/hylla-test-support/Cargo.toml");
        let args = cargo_build_args(&manifest, name, &target_dir, &folder);
        let status = stand_in_cargo(std::process::Command::new(env!("CARGO")), &args)
            .status()
            .unwrap_or_else(|e| panic!("run cargo build for {name}: {e}"));
        assert!(status.success(), "building {name} failed");
    });
    program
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

/// The environment keys the cargo that builds a stand-in does not inherit from the test. Under a
/// coverage run they make every program cargo builds write coverage profiles, and a stand-in is
/// no code under measure. Every other key, `RUSTC_WRAPPER` (the shared compile cache) too, is
/// inherited. `cargo xtask stand-ins` holds a copy equal to this.
pub const STAND_IN_CARGO_DROPPED_ENV: [&str; 3] =
    ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "LLVM_PROFILE_FILE"];

/// `cargo`, with `args`, made into the build of a stand-in: without the keys of
/// [`STAND_IN_CARGO_DROPPED_ENV`] in its environment.
fn stand_in_cargo(
    mut cargo: std::process::Command,
    args: &[std::ffi::OsString],
) -> std::process::Command {
    cargo.args(args);
    for key in STAND_IN_CARGO_DROPPED_ENV {
        cargo.env_remove(key);
    }
    cargo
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

/// Runs `build` for `program` unless an earlier call in this process already built it. The lock
/// is held across the build, so two threads never ask cargo for the same program at once. A build
/// that panicked records nothing, so the next call asks cargo again.
fn build_once(
    built: &std::sync::Mutex<std::collections::BTreeSet<std::path::PathBuf>>,
    program: &std::path::Path,
    build: impl FnOnce(),
) {
    let mut built = built
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if built.contains(program) {
        return;
    }
    build();
    built.insert(program.to_path_buf());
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
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::sync::Mutex;

    use super::{Get, STAND_IN_CARGO_DROPPED_ENV, build_once, cargo_build_args, how_to_get};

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

    /// Each stand-in is a binary of this package, so `cargo build --bin` of it here builds it.
    #[test]
    fn every_stand_in_is_a_binary_of_this_package() {
        let bins = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/bin");
        for name in super::STAND_INS {
            assert!(
                bins.join(format!("{name}.rs")).is_file(),
                "{name} is no binary of hylla-test-support"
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

    /// The cargo a test asks builds no stand-in under a coverage run's flags, and keeps the rest
    /// of the test's environment: the shared compile cache above all. The test's environment is
    /// a hand-written fake set on a command that is never started.
    #[test]
    fn a_stand_in_build_drops_only_the_coverage_keys() {
        let inherited = [
            ("RUSTFLAGS", "-C instrument-coverage"),
            ("CARGO_ENCODED_RUSTFLAGS", "-Cinstrument-coverage"),
            ("LLVM_PROFILE_FILE", "/t/%p.profraw"),
            ("RUSTC_WRAPPER", "sccache"),
            ("CARGO_TARGET_DIR", "/t"),
            ("PATH", "/bin"),
        ];
        let mut fake = std::process::Command::new("cargo");
        fake.envs(inherited);
        let cargo = super::stand_in_cargo(fake, &["build".into()]);
        let env: Vec<(String, Option<String>)> = cargo
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        let cases = [
            ("RUSTFLAGS", None),
            ("CARGO_ENCODED_RUSTFLAGS", None),
            ("LLVM_PROFILE_FILE", None),
            ("RUSTC_WRAPPER", Some("sccache")),
            ("CARGO_TARGET_DIR", Some("/t")),
            ("PATH", Some("/bin")),
        ];
        for (key, want) in cases {
            let got = env
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_deref());
            assert_eq!(got, Some(want), "{key}");
        }
        let dropped: Vec<&str> = cases
            .iter()
            .filter_map(|(k, v)| v.is_none().then_some(*k))
            .collect();
        assert_eq!(dropped, STAND_IN_CARGO_DROPPED_ENV);
        assert_eq!(cargo.get_args().collect::<Vec<_>>(), ["build"]);
    }

    #[test]
    fn cargo_is_asked_once_per_program_in_a_process() {
        let built = Mutex::new(BTreeSet::new());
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
            build_once(&built, Path::new(program), || {
                calls
                    .lock()
                    .unwrap()
                    .push(program.rsplit('/').next().unwrap());
            });
            assert_eq!(*calls.lock().unwrap(), expected, "{case}");
        }
    }

    #[test]
    fn a_build_that_panicked_is_asked_again() {
        let built = Mutex::new(BTreeSet::new());
        let program = Path::new("/t/debug/a");
        let failed =
            std::panic::catch_unwind(|| build_once(&built, program, || panic!("no cargo")));
        assert!(failed.is_err());
        let mut asked = false;
        build_once(&built, program, || asked = true);
        assert!(asked, "the next call asks cargo again");
    }
}
