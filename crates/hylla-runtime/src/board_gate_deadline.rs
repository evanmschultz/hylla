use std::num::NonZeroU64;

use hylla_harness::lagom_gate::{GateInvocation, LagomGateError, serve_gate_with_board_deadline};

/// A loaded board server can take more than Lagom's 10 s to initialize.
/// This stays below the client's reported (unverified) 30 s connection limit.
const BOARD_PROBE_TIMEOUT_MS: NonZeroU64 = NonZeroU64::new(25_000).unwrap();

/// Serves the verified launch with the board budget only for board-channel probes.
///
/// # Errors
/// Returns the gate's record, validation or transport error.
pub async fn serve_gate(invocation: GateInvocation) -> Result<(), LagomGateError> {
    with_board_probe_budget(invocation, serve_gate_with_board_deadline).await
}

fn with_board_probe_budget<T>(
    invocation: GateInvocation,
    start: impl FnOnce(GateInvocation, NonZeroU64) -> T,
) -> T {
    start(invocation, BOARD_PROBE_TIMEOUT_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_forwards_twenty_five_seconds_to_board_gate() {
        let invocation = GateInvocation {
            record: "mint.json".into(),
            record_digest: hylla_harness::RecordDigest::of(b"record"),
            upstream: Vec::new(),
        };
        let received = with_board_probe_budget(invocation, |_, deadline| deadline);
        assert_eq!(received.get(), 25_000);
    }
}
