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
/// Cargo is asked on the first call in each test process, and it alone decides whether the agent
/// is fresh: it rebuilds only when an input changed (the agent's source, the library and the
/// dependencies it links, the toolchain, the profile). A file-time check of the source alone
/// would serve a stale agent after any other input changed, and a restored build cache makes
/// old files look new; a stale agent hides a change from the test that exists to catch it.
/// Later calls in the same process reuse that answer, so a plain `cargo test` asks once.
///
/// `reference_bin` is any `CARGO_BIN_EXE_*` path from the calling crate; the profile directory it
/// sits in is where the agent must land so both binaries come from one build.
///
/// # Panics
/// If cargo cannot be run, the build fails, or the reference path has no profile directory — every
/// one of which would otherwise surface as a missing-program spawn error much later.
#[must_use]
pub fn build_scripted_enrichment_agent(reference_bin: &std::path::Path) -> std::path::PathBuf {
    build_bin(reference_bin, "scripted_enrichment_agent")
}

/// Build `scripted_node_agent` and return its path, on the same terms as
/// [`build_scripted_enrichment_agent`].
///
/// # Panics
/// As [`build_scripted_enrichment_agent`].
#[must_use]
pub fn build_scripted_node_agent(reference_bin: &std::path::Path) -> std::path::PathBuf {
    build_bin(reference_bin, "scripted_node_agent")
}

/// Build `recording_lsp_server` beside the calling test binary and return its path, on the same
/// terms as [`build_scripted_enrichment_agent`]: a language server stand-in that records the
/// `initialize` params it is sent.
///
/// # Panics
/// As [`build_scripted_enrichment_agent`], or when this test binary does not sit in
/// `<profile>/deps`.
#[must_use]
pub fn build_recording_lsp_server() -> std::path::PathBuf {
    build_in(&own_profile_dir(), "recording_lsp_server")
}

/// Build `refusing_board_mcp` beside the calling test binary and return its path, on the same
/// terms as [`build_recording_lsp_server`]: an MCP server stand-in whose board refuses a read.
///
/// # Panics
/// As [`build_recording_lsp_server`].
#[must_use]
pub fn build_refusing_board_mcp() -> std::path::PathBuf {
    build_in(&own_profile_dir(), "refusing_board_mcp")
}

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
    let target_dir = profile_dir
        .parent()
        .unwrap_or_else(|| panic!("{profile_dir:?} has no target directory"));

    let agent = profile_dir.join(name);
    static BUILT: std::sync::Mutex<std::collections::BTreeSet<std::path::PathBuf>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    build_once(&BUILT, &agent, || {
        let manifest = hylla_config::source_root::active_workspace_root()
            .expect("scripted agent requires an active Hylla workspace")
            .join("crates/hylla-test-support/Cargo.toml");
        let status = std::process::Command::new(env!("CARGO"))
            .args(cargo_build_args(&manifest, name, target_dir, profile_dir))
            .status()
            .unwrap_or_else(|e| panic!("run cargo build for {name}: {e}"));
        assert!(status.success(), "building {name} failed");
    });
    agent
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

/// The `cargo build` arguments that put `name` into `profile_dir` under `target_dir`.
fn cargo_build_args(
    manifest: &std::path::Path,
    name: &str,
    target_dir: &std::path::Path,
    profile_dir: &std::path::Path,
) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = vec!["build".into(), "--manifest-path".into()];
    args.push(manifest.into());
    args.extend(["--bin".into(), name.into(), "--target-dir".into()]);
    args.push(target_dir.into());
    if profile_dir.file_name().and_then(std::ffi::OsStr::to_str) == Some("release") {
        args.push("--release".into());
    }
    args
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::sync::Mutex;

    use super::{build_once, cargo_build_args};

    #[test]
    fn the_cargo_arguments_follow_the_profile_folder() {
        let cases: [(&str, &str, bool); 3] = [
            ("debug", "/t/debug", false),
            ("release", "/t/release", true),
            ("a custom profile", "/t/fast", false),
        ];
        for (case, profile_dir, release) in cases {
            let args = cargo_build_args(
                Path::new("/w/Cargo.toml"),
                "scripted_node_agent",
                Path::new("/t"),
                Path::new(profile_dir),
            );
            let mut expected = vec![
                "build",
                "--manifest-path",
                "/w/Cargo.toml",
                "--bin",
                "scripted_node_agent",
                "--target-dir",
                "/t",
            ];
            if release {
                expected.push("--release");
            }
            assert_eq!(args, expected, "{case}");
        }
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
