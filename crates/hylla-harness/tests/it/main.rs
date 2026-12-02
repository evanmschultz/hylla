//! The integration tests of `hylla-harness`, in one test program so the crate links once.

/// The shipped profiles stay in `tests/support/`: `hylla-runtime` includes the same file.
#[path = "../support"]
mod support {
    pub mod shipped;
}

mod authority_mint_boundary;
mod isolation_live;
mod live_parse;
mod workflow_spawn_live;
mod workflow_spawner_live_binary;
