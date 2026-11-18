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
/// The build is skipped only when the binary is strictly NEWER than its source, which is the same
/// question cargo asks — but asked without taking cargo's package-cache lock, which concurrent
/// lanes hold long enough to blow a test timeout. Serving a stale binary would make a mutation of
/// the agent invisible to the test that exists to catch it, so the check is a freshness test and
/// never a mere existence test. It is sound because the agent's only inputs are its own source and
/// `serde_json`.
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

fn build_bin(reference_bin: &std::path::Path, name: &str) -> std::path::PathBuf {
    let profile_dir = reference_bin
        .parent()
        .unwrap_or_else(|| panic!("{reference_bin:?} has no profile directory"));
    let target_dir = profile_dir
        .parent()
        .unwrap_or_else(|| panic!("{profile_dir:?} has no target directory"));

    let agent = profile_dir.join(name);
    let package = hylla_config::source_root::active_workspace_root()
        .expect("scripted agent requires an active Hylla workspace")
        .join("crates/hylla-test-support");
    let source = package.join("src/bin").join(format!("{name}.rs"));
    let modified = |path: &std::path::Path| path.metadata().and_then(|meta| meta.modified()).ok();
    if let (Some(built), Some(edited)) = (modified(&agent), modified(&source))
        && built > edited
    {
        return agent;
    }

    let mut cargo = std::process::Command::new(env!("CARGO"));
    cargo.args(["build", "--manifest-path"]);
    cargo.arg(package.join("Cargo.toml"));
    cargo.args(["--bin", name, "--target-dir"]);
    cargo.arg(target_dir);
    if profile_dir.file_name().and_then(std::ffi::OsStr::to_str) == Some("release") {
        cargo.arg("--release");
    }
    let status = cargo
        .status()
        .unwrap_or_else(|e| panic!("run cargo build for {name}: {e}"));
    assert!(status.success(), "building {name} failed");

    agent
}
