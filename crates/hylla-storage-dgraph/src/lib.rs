//! DGraph storage adapter for Hylla — the second backend behind the
//! [`hylla_storage::Storage`] trait (SPEC: ONE trait, BOTH adapters).
//!
//! This unit (`dgraph-client`) lands the connection primitive every later
//! unit builds on: [`client::DgraphClient`] wraps a hand-rolled
//! `tonic`/`prost` gRPC client over DGraph's `api.proto` (see `build.rs` for
//! why this is hand-rolled rather than `tonic-build`-generated) and exposes
//! `ensure_schema` (the `Alter` RPC, i.e. a DQL schema alter). Later units
//! (`dgraph-apply`, `dgraph-reads+search`) add `apply`/reads/search on top
//! of this same client and eventually the full `impl Storage for
//! DgraphStorage` — deliberately deferred here, matching the incremental
//! pattern `hylla-storage-turso` used.

/// Generated protobuf message types for DGraph's `api.proto` (see
/// `build.rs`). Only messages/enums are generated — `prost-build` does not
/// emit code for the `service Dgraph { ... }` block, so [`client`] hand-rolls
/// the RPC call sites against these types.
pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/api.rs"));
}

pub mod client;
pub mod retry;
pub mod schema;

pub use client::{DgraphClient, DgraphClientError};
