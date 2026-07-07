//! Compiles `proto/api.proto` — DGraph's gRPC surface (Login/Query/Alter/
//! CommitOrAbort/... over `dgo`'s `api` package) — into Rust message types
//! with `prost-build`.
//!
//! Per `docs/DEPENDENCIES.md`'s ruling, this crate hand-rolls its DGraph
//! client on top of `tonic`/`prost` rather than adopting the stale
//! `dgraph-tonic` crate. `prost-build` only turns `message`/`enum`
//! definitions into Rust types — it does not generate service-trait/client
//! code for the `service Dgraph { ... }` block (that would need
//! `tonic-build`, which is not a dependency here); `src/client.rs` hand-rolls
//! the RPC call sites (`tonic::client::Grpc::unary`) against the message
//! types this build script produces.

fn main() {
    // Re-run only when the proto actually changes, not on every build.
    println!("cargo:rerun-if-changed=proto/api.proto");

    prost_build::compile_protos(&["proto/api.proto"], &["proto/"])
        .expect("failed to compile proto/api.proto — is `protoc` on PATH?");
}
