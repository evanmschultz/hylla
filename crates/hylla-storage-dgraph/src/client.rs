//! Hand-rolled `tonic`/`prost` gRPC client for DGraph's `api.proto` surface.
//!
//! `prost-build` (see `build.rs`) only generates the [`crate::pb`] message
//! types — it does not generate a service client, because that would
//! require `tonic-build` (not a dependency of this crate per
//! `docs/DEPENDENCIES.md`'s "hand-roll rather than adopt a codegen
//! framework" ruling). [`ProstCodec`] and [`DgraphClient`] below are exactly
//! the pieces `tonic-build` would otherwise generate: a `tonic::codec::Codec`
//! that (de)serializes `prost::Message` types over the wire, and a thin
//! client that issues unary RPCs against known `/api.Dgraph/<Method>` paths
//! via [`tonic::client::Grpc::unary`].

use std::marker::PhantomData;

use prost::Message;
use thiserror::Error;
use tonic::client::Grpc;
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::codegen::http::uri::PathAndQuery;
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Status};

use crate::pb::{Operation, Payload};

/// A `tonic::codec::Codec` that (de)serializes any pair of `prost::Message`
/// types — the hand-rolled equivalent of what `tonic-build` generates per
/// RPC method, parameterized once here instead of once per call site.
#[derive(Debug)]
struct ProstCodec<Enc, Dec>(PhantomData<fn() -> (Enc, Dec)>);

impl<Enc, Dec> Default for ProstCodec<Enc, Dec> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<Enc, Dec> Codec for ProstCodec<Enc, Dec>
where
    Enc: Message + Send + 'static,
    Dec: Message + Default + Send + 'static,
{
    type Encode = Enc;
    type Decode = Dec;
    type Encoder = ProstEncoder<Enc>;
    type Decoder = ProstDecoder<Dec>;

    fn encoder(&mut self) -> Self::Encoder {
        ProstEncoder(PhantomData)
    }

    fn decoder(&mut self) -> Self::Decoder {
        ProstDecoder(PhantomData)
    }
}

#[derive(Debug)]
struct ProstEncoder<T>(PhantomData<fn() -> T>);

impl<T: Message> Encoder for ProstEncoder<T> {
    type Item = T;
    type Error = Status;

    fn encode(&mut self, item: Self::Item, dst: &mut EncodeBuf<'_>) -> Result<(), Self::Error> {
        item.encode(dst)
            .map_err(|err| Status::internal(format!("failed to encode dgraph request: {err}")))
    }
}

#[derive(Debug)]
struct ProstDecoder<T>(PhantomData<fn() -> T>);

impl<T: Message + Default> Decoder for ProstDecoder<T> {
    type Item = T;
    type Error = Status;

    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<Self::Item>, Self::Error> {
        T::decode(src)
            .map(Some)
            .map_err(|err| Status::internal(format!("failed to decode dgraph response: {err}")))
    }
}

/// Errors [`DgraphClient`] construction and RPC calls can fail with.
///
/// Every adapter-observable failure mode branches on its own variant — never
/// on `Display` text — per the workspace error-handling rule (see
/// `hylla_storage::StorageError`'s doc comment for the same reasoning
/// applied to the `Storage` trait this client eventually backs).
#[derive(Debug, Error)]
pub enum DgraphClientError {
    /// `endpoint` was not a well-formed URI `tonic::transport::Endpoint`
    /// could parse (e.g. missing scheme).
    #[error("invalid dgraph endpoint {endpoint:?}: {source}")]
    InvalidEndpoint {
        /// The rejected endpoint string.
        endpoint: String,
        #[source]
        source: tonic::transport::Error,
    },

    /// The eager [`DgraphClient::connect`] failed to establish the
    /// TCP/HTTP2 connection (server down, wrong port, TLS mismatch, ...).
    #[error("failed to connect to dgraph at {endpoint}: {source}")]
    Connect {
        /// The endpoint that could not be reached.
        endpoint: String,
        #[source]
        source: tonic::transport::Error,
    },

    /// The underlying transport was not ready to accept the given RPC —
    /// distinct from [`DgraphClientError::Rpc`] because this fires before
    /// the request is even sent (e.g. the lazily-connected channel's first
    /// connection attempt failed).
    #[error("dgraph transport was not ready for the {rpc} rpc: {source}")]
    NotReady {
        /// The RPC method name that could not be dispatched (e.g. `"Alter"`).
        rpc: &'static str,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
    },

    /// The server returned a gRPC error status for the given RPC.
    #[error("dgraph {rpc} rpc failed: {source}")]
    Rpc {
        /// The RPC method name that failed (e.g. `"Alter"`).
        rpc: &'static str,
        #[source]
        source: Status,
    },
}

/// A hand-rolled DGraph gRPC client over `api.proto`'s `Dgraph` service.
///
/// This unit lands connection + `ensure_schema` (the `Alter` RPC, DGraph's
/// DQL schema-alter operation); later units (`dgraph-apply`,
/// `dgraph-reads+search`) add `Query`/mutation call sites on top of the same
/// [`Grpc<Channel>`] this wraps.
pub struct DgraphClient {
    inner: Grpc<Channel>,
}

impl DgraphClient {
    /// Builds a client against `endpoint` (e.g. `"http://127.0.0.1:9080"`)
    /// without touching the network — the underlying `Channel` is
    /// lazy-connected, deferring its first handshake to the first RPC.
    ///
    /// This is what the unit tier exercises: proving the generated proto
    /// types and client construction compile and run without Docker or a
    /// live DGraph. [`Self::connect`] is the eager sibling the `#[ignore]`d
    /// dgraph tier uses against a real `dgraph/standalone` container.
    ///
    /// # Errors
    /// Returns [`DgraphClientError::InvalidEndpoint`] if `endpoint` is not a
    /// well-formed URI.
    pub fn connect_lazy(endpoint: impl Into<String>) -> Result<Self, DgraphClientError> {
        let endpoint = endpoint.into();
        let ep = Endpoint::from_shared(endpoint.clone())
            .map_err(|source| DgraphClientError::InvalidEndpoint { endpoint, source })?;
        Ok(Self {
            inner: Grpc::new(ep.connect_lazy()),
        })
    }

    /// Eagerly connects to `endpoint`, returning only once the TCP/HTTP2
    /// handshake completes.
    ///
    /// # Errors
    /// Returns [`DgraphClientError::InvalidEndpoint`] if `endpoint` is not a
    /// well-formed URI, or [`DgraphClientError::Connect`] if the handshake
    /// itself fails.
    pub async fn connect(endpoint: impl Into<String>) -> Result<Self, DgraphClientError> {
        let endpoint = endpoint.into();
        let ep = Endpoint::from_shared(endpoint.clone()).map_err(|source| {
            DgraphClientError::InvalidEndpoint {
                endpoint: endpoint.clone(),
                source,
            }
        })?;
        let channel = ep
            .connect()
            .await
            .map_err(|source| DgraphClientError::Connect { endpoint, source })?;
        Ok(Self {
            inner: Grpc::new(channel),
        })
    }

    /// Applies `schema` via DGraph's `Alter` RPC — a DQL schema alter, the
    /// mechanism DGraph uses to declare/extend predicates and types ahead of
    /// any write. Idempotent on the DGraph side (re-altering an unchanged
    /// schema is a no-op), so callers may call this on every startup rather
    /// than tracking whether the schema was already applied.
    ///
    /// # Errors
    /// Returns [`DgraphClientError::NotReady`] if the transport could not be
    /// readied for the call, or [`DgraphClientError::Rpc`] if the server
    /// rejected the schema (e.g. a malformed DQL schema string).
    pub async fn ensure_schema(
        &mut self,
        schema: impl Into<String>,
    ) -> Result<(), DgraphClientError> {
        self.inner
            .ready()
            .await
            .map_err(|source| DgraphClientError::NotReady {
                rpc: "Alter",
                source: source.into(),
            })?;

        let request = Request::new(Operation {
            schema: schema.into(),
            ..Default::default()
        });
        let path = PathAndQuery::from_static("/api.Dgraph/Alter");
        let codec = ProstCodec::<Operation, Payload>::default();

        self.inner
            .unary(request, path, codec)
            .await
            .map(|_response| ())
            .map_err(|source| DgraphClientError::Rpc {
                rpc: "Alter",
                source,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unit tier: proto types compile (`Operation`/`Payload` construct and
    /// round-trip through `..Default::default()`) and a client can be built
    /// against a well-formed endpoint without any network I/O.
    #[tokio::test]
    async fn connect_lazy_builds_a_client_without_touching_the_network() {
        let client = DgraphClient::connect_lazy("http://127.0.0.1:9080");
        assert!(client.is_ok());
    }

    /// An endpoint that isn't a well-formed URI is rejected up front rather
    /// than surfacing as an opaque connect-time failure later.
    #[test]
    fn connect_lazy_rejects_an_invalid_endpoint() {
        let result = DgraphClient::connect_lazy("not a uri");
        assert!(matches!(
            result,
            Err(DgraphClientError::InvalidEndpoint { .. })
        ));
    }

    /// A generated proto message round-trips through prost's `Message`
    /// trait, proving `build.rs`'s codegen produced usable types (not just
    /// that the crate compiled by accident).
    #[test]
    fn operation_message_encodes_and_decodes() {
        let op = Operation {
            schema: "name: string @index(exact) .".to_string(),
            ..Default::default()
        };
        let mut buf = Vec::new();
        op.encode(&mut buf).expect("encode");
        let decoded = Operation::decode(buf.as_slice()).expect("decode");
        assert_eq!(decoded.schema, op.schema);
    }

    /// dgraph tier: proves `connect` + `ensure_schema` against a real
    /// `dgraph/standalone:v25.3.5` container — not exercised on the fast
    /// unit tier, so a skipped run reports SKIP (via `#[ignore]`) rather
    /// than a false PASS. Run with:
    /// `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
    /// (Docker must be up).
    #[tokio::test]
    #[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
    async fn connect_and_ensure_schema_against_real_dgraph() {
        let container = hylla_test_support::containers::start_dgraph()
            .await
            .expect("start dgraph/standalone container");
        let port = container
            .get_host_port_ipv4(hylla_test_support::containers::DGRAPH_GRPC_PORT)
            .await
            .expect("mapped grpc port");

        let mut client = DgraphClient::connect(format!("http://127.0.0.1:{port}"))
            .await
            .expect("connect to dgraph");

        client
            .ensure_schema("hylla_client_test_name: string @index(exact) .")
            .await
            .expect("ensure_schema (Alter) should succeed against a live dgraph");
    }
}
