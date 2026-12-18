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
    with_board_probe_budget(|budget| {
        serve_gate_with_board_deadline(
            invocation,
            ProbeDeadline::new(budget).expect("positive board probe budget"),
        )
    })
    .await
}

fn with_board_probe_budget<T>(start: impl FnOnce(Duration) -> T) -> T {
    start(BOARD_PROBE_TIMEOUT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_forwards_twenty_five_seconds_to_board_gate() {
        let received = with_board_probe_budget(|budget| budget.as_millis());
        assert_eq!(received, 25_000);
    }
}
