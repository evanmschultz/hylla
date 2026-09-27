//! The devserver names itself as the gate of every agent it spawns, so its `main` must answer the
//! gate argv before it binds anything. Only the built binary can show that.

#![cfg(feature = "devserver")]

/// With no `lagom` on `PATH`, the devserver launched as a gate projects the listing, refuses a
/// forbidden argument, and pins the clean call.
#[test]
fn the_devserver_binary_serves_the_gate_with_no_lagom_on_path() {
    hylla_test_support::gate_probe::assert_serves_the_gate(std::path::Path::new(env!(
        "CARGO_BIN_EXE_devserver"
    )));
}
