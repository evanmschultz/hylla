//! Container bootstrap helpers for env-gated (`dgraph`-tier) integration
//! tests.
//!
//! Wave 6's `hylla-storage-dgraph` needs a real `dgraph/standalone:v25.3.5`
//! instance to prove the [`crate::storage_contract_suite`] against a second
//! backend — per the workspace rule that storage paths use real
//! testcontainers, never a mock of DGraph's gRPC/DQL surface. Centralizing
//! the bootstrap here means every adapter test that needs a live DGraph
//! builds the identical container (same pinned tag, same ports, same
//! readiness condition) instead of each crate hand-rolling its own
//! `GenericImage` config and silently drifting apart.

use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, GenericImage, TestcontainersError};

/// DGraph Alpha's exposed gRPC port — what the `tonic`/`dgo`-style client in
/// `hylla-storage-dgraph` connects to.
pub const DGRAPH_GRPC_PORT: u16 = 9080;

/// DGraph Alpha's exposed HTTP port (health/admin endpoints, e.g.
/// `/health`), useful for a readiness probe independent of the gRPC client.
pub const DGRAPH_HTTP_PORT: u16 = 8080;

/// Starts a `dgraph/standalone:v25.3.5` container and waits for Alpha to log
/// its ready message, returning the running container so the caller can read
/// its mapped host ports via `ContainerAsync::get_host_port_ipv4`.
///
/// Pinned to `v25.3.5` per `docs/DEPENDENCIES.md` — never "latest", so every
/// test run (and CI) exercises the exact server version the product targets,
/// not whatever happens to be current when the image is pulled.
///
/// # Errors
/// Propagates whatever `testcontainers` reports (Docker unavailable, image
/// pull failure, readiness timeout) — callers in `#[ignore]`-gated `dgraph`
/// tier tests must let this fail loudly (a real error, `#[ignore]` reported
/// as SKIP when the tier isn't run) rather than swallowing it into a silent
/// pass.
pub async fn start_dgraph() -> Result<ContainerAsync<GenericImage>, TestcontainersError> {
    GenericImage::new("dgraph/standalone", "v25.3.5")
        .with_exposed_port(DGRAPH_GRPC_PORT.tcp())
        .with_exposed_port(DGRAPH_HTTP_PORT.tcp())
        .with_wait_for(WaitFor::message_on_stdout("Server is ready"))
        .start()
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compile-time proof the helper's signature/import wiring is correct —
    /// actually starting the container requires Docker and is exercised by
    /// the (future, `#[ignore]`-gated) Wave 6 dgraph-tier tests, not here.
    fn _assert_start_dgraph_is_a_future_of_the_expected_type() {
        fn assert_is_fn<F, Fut>(_f: F)
        where
            F: Fn() -> Fut,
            Fut: std::future::Future<
                    Output = Result<ContainerAsync<GenericImage>, TestcontainersError>,
                >,
        {
        }
        assert_is_fn(start_dgraph);
    }
}
