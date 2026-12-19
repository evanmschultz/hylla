//! The heavy-run queue service: its typed config, its pure submit check, its requester identity,
//! its run store, its notice outbox, its socket protocol and client, the builder slots it takes,
//! and the service that queues runs and hands each admitted one to a runner. Nothing here talks to
//! the board: a holder's client writes its own notices. A runner starts runs; the one runner here,
//! the fixture runner, starts only its reviewed fixture job, as fixture proof.
//!
//! # Verification
//!
//! The service's own checks, in this order. The run service admits the lines of steps 1 and 5.
//! Steps 2 to 4 go through `cargo xtask heavy-run`: they need `HQ_FIXTURE_*` keys in the
//! environment, and the run service refuses those keys.
//!
//! 1. `cargo test --locked -p xtask --lib heavy_queue` and
//!    `cargo test --locked -p xtask --test heavy_queue_service`; then
//!    `cargo clippy --locked -p xtask --test heavy_queue_fixture -- -D warnings`, which lints the
//!    fixture target by name, since `--all-targets` leaves out a `test = false` target. It
//!    needs no `HQ_FIXTURE_RUSTC`.
//! 2. Preflight for the live fixture, before anything runs:
//!    - `HQ_FIXTURE_RUSTC` is set to the exact installed 1.100.1 toolchain's own `bin/rustc`,
//!      made canonical before it is checked or run: a regular file inside
//!      `.rustup/toolchains/<name>/`, never a rustup proxy and never searched for;
//!      `"$HQ_FIXTURE_RUSTC" -vV` shows `release: 1.100.1`.
//!    - `HQ_FIXTURE_RUSTC_SHA256` and `HQ_FIXTURE_CARGO_SHA256` carry reviewed launcher digests
//!      when a run is to count as reviewed; without them the test derives its own, which is
//!      fixture evidence only.
//!    - The gate's `gate-e2e-running` marker is absent and the build volume has 25 GiB free.
//! 3. `cargo test --locked -p xtask --test heavy_queue_fixture -- --nocapture`, by name: the target
//!    sets `test = false` in `xtask/Cargo.toml`, so no default test run or product gate selects
//!    it. Every case in the target is required: its result must read 0 failed and 0 ignored. With
//!    `HQ_FIXTURE_RUSTC` unset each case fails and says why; none passes without it.
//! 4. `cargo clippy --locked -p xtask --test heavy_serve_fixture -- -D warnings`, then
//!    `cargo test --locked -p xtask --test heavy_serve_fixture -- --nocapture`, by name, with
//!    `HQ_FIXTURE_RUSTC` as above, `HQ_FIXTURE_VOLUME` naming the mounted build volume, and the
//!    outer reservation orch took by hand: `HQ_FIXTURE_RESERVATION`, exactly one of that volume's
//!    slot folders, and `HQ_FIXTURE_RESERVATION_LINE`, the line its holder file reads. It runs the
//!    built `heavy serve-fixture` (`demo`) with its own lock root and state root in an evidence
//!    folder on that volume named by the line's digest, under the real admission checks, and only
//!    reads the reservation, which stays held for orch. That target sets `test = false` too; every
//!    case in it is required: its result must read 0 failed and 0 ignored.
//! 5. `cargo clippy --locked -p xtask --test heavy_queue_restart -- -D warnings`, then
//!    `cargo test --locked -p xtask --test heavy_queue_restart -- --nocapture`, by name, on macOS.
//!    No gate round runs it yet. The test reads only a
//!    `gate-e2e-running` marker inside its own folder, so the gate's real marker does not change
//!    its result. It attaches a 16 MB disk image of its own with `hdiutil`, stops and restarts a
//!    real `heavy serve` on one state folder, and detaches the image by the device its attach
//!    named. It uses no TCP port and writes, mounts and binds nothing outside its own temporary
//!    folder, so two runs in a row, or a run beside other tests, do not meet. Admission still reads
//!    the machine's real memory pressure, and its config holds only at critical: beside heavy
//!    runs, a critical pressure holds the run, and the test fails at its patience. That target sets `test = false` too; its one case is required: its result
//!    must read 0 failed and 0 ignored.
//!
//! What this shows is fixture proof only: not repository jobs, requester identity, the compiler
//! driver library, same-user immutability or Ghostty timing. `heavy serve-fixture` (`demo`)
//! shows two runs of the same fixture job through one private service from the command line,
//! and no more.

// Fixture proof only: the live acceptance of `heavy serve-fixture` under orch's outer
// reservation, run by `heavy accept` and the `heavy_serve_fixture` target; it reads process start
// times and free space through macOS-only modules.
#[cfg(target_os = "macos")]
pub mod acceptance;
// The production runner: each admitted run's own command, its process group watched through
// kqueue and libproc, beside the macOS-only service.
#[cfg(target_os = "macos")]
pub mod command_runner;
pub mod config;
// Fixture proof only: `heavy serve-fixture`, one private service with no socket, one in-memory
// requester and two runs of the fixture runner's fixed job, beside the macOS-only service.
#[cfg(target_os = "macos")]
pub mod demo;
// The seam for the service's own fsyncs, counted and skipped in this crate's unit tests; the slot
// lock writes in `crate::heavy_run` sync themselves.
#[cfg(unix)]
mod durable;
// The production facts reader implements the macOS-only service's trait.
#[cfg(target_os = "macos")]
pub mod facts;
// The secret-file issuer reads the effective uid and makes owner-only files through the
// macOS-only libc dependency.
#[cfg(target_os = "macos")]
pub mod file_issuer;
// Fixture proof only: a runner of one reviewed job shape under Seatbelt, kqueue and libproc,
// beside the macOS-only service.
#[cfg(target_os = "macos")]
pub mod fixture_runner;
// Only the Unix socket protocol and service use it, and its test-only issuer draws credentials
// from /dev/urandom through the store.
#[cfg(unix)]
pub mod identity;
// The production slots: heavy-run's lock folders, with the free-space check through libc's
// statvfs, the macOS-only dependency.
#[cfg(target_os = "macos")]
pub mod lock_slots;
// Admission by measurement: a configured count of slots, the load, the memory pressure and swap,
// read through the macOS-only libc dependency.
#[cfg(target_os = "macos")]
pub mod measured_slots;
// Operator jobs: the config's job tables everywhere; the start and the end, which spawn through
// the command runner's pieces, beside the macOS-only service.
pub mod operator_job;
// A lane's recorded owner, which the Unix-only outbox reads when it writes a notice of the
// lane's run.
#[cfg(unix)]
pub mod lane_owner;
// The outbox shares the store's owner-only, fsynced file writes.
#[cfg(unix)]
pub mod outbox;
// Opens the store and the outbox together, so one service owns both.
#[cfg(unix)]
pub mod owned;
// The protocol and client speak over a Unix socket.
#[cfg(unix)]
pub mod protocol;
pub mod request;
// Each run's owned folders, made and removed with Unix file modes.
#[cfg(unix)]
pub mod run_home;
// `heavy serve`: the parts joined into the service real sessions submit to, beside the
// macOS-only service.
#[cfg(target_os = "macos")]
pub mod serve;
// The peer check reads getpeereid, through the macOS-only libc dependency.
#[cfg(target_os = "macos")]
pub mod service;
// The store's owner-only folders and fsyncs use Unix file modes.
#[cfg(unix)]
pub mod store;
// A run's weight, judged from its argv alone, for the service's weight cap.
pub mod weight;

pub use config::{Assignment, CONFIG_FILE, Config, RunEnv};
pub use request::{Admitted, Denied, Facts, JobsCap, Request, check};
