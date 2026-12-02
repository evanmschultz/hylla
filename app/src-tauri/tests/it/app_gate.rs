//! The desktop app names itself as the gate of every agent it spawns, so its `main` must answer
//! the gate argv before any window starts. Only the built binary can show that.

/// With no `lagom` on `PATH`, the app binary launched as a gate projects the listing, refuses a
/// forbidden argument, and pins the clean call — and opens no window doing it.
#[test]
fn the_app_binary_serves_the_gate_with_no_lagom_on_path() {
    hylla_test_support::gate_probe::assert_serves_the_gate(std::path::Path::new(env!(
        "CARGO_BIN_EXE_hylla-app"
    )));
}
