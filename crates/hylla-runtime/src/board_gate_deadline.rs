use std::time::Duration;

use hylla_harness::lagom_gate::{
    GateInvocation, LagomGateError, ProbeDeadline, serve_gate_with_board_deadline,
};

/// A loaded board server can take more than Lagom's 10 s to initialize.
/// This stays below the client's reported (unverified) 30 s connection limit.
const BOARD_PROBE_TIMEOUT: Duration = Duration::from_secs(25);

/// Serves the verified launch with the board budget only for board-channel probes.
///
/// # Errors
/// Returns the gate's record, validation or transport error.
pub async fn serve_gate(invocation: GateInvocation) -> Result<(), LagomGateError> {
    serve_gate_with_board_deadline(
        invocation,
        ProbeDeadline::new(BOARD_PROBE_TIMEOUT).expect("positive board probe budget"),
    )
    .await
}
