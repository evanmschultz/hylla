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

use crate::pb::{
    Mutation, Operation, Payload, Request as DqlRequest, Response as DqlResponse, TxnContext,
};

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
/// Covers connection, schema (`Alter`), reads/writes (`Query`, which DGraph
/// also uses for mutations — see [`Self::mutate`]'s doc comment), and
/// transaction finalization (`CommitOrAbort`). Later units (`dgraph-apply`,
/// `dgraph-reads+search`) build the `Storage` port's `apply`/reads/search on
/// top of these same call sites and the same [`Grpc<Channel>`] this wraps.
///
/// `Clone` is derived deliberately: `Grpc<Channel>` is `Clone` because
/// `Channel` itself is a cheap, `Send`+`Sync` handle onto a pooled HTTP/2
/// connection (cloning it does not open a new socket) — the same pattern
/// `tonic`-generated service clients rely on to let callers issue concurrent
/// RPCs from independent clones rather than serializing every call behind a
/// shared lock. [`crate::DgraphStorage`] clones this per attempt instead of
/// wrapping one instance in a `Mutex`, so two callers' `apply()`s can have
/// genuinely overlapping DGraph transactions (see that struct's doc comment).
#[derive(Clone)]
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
        self.call::<Operation, Payload>(
            Operation {
                schema: schema.into(),
                ..Default::default()
            },
            "/api.Dgraph/Alter",
            "Alter",
        )
        .await
        .map(|_payload| ())
    }

    /// Runs a read-only-or-not DQL `query` in a fresh transaction (equivalent
    /// to [`Self::query_in_txn`] with `start_ts: 0`, which lets the server
    /// assign a new one).
    ///
    /// # Errors
    /// See [`Self::query_in_txn`].
    pub async fn query(
        &mut self,
        query: impl Into<String>,
    ) -> Result<DqlResponse, DgraphClientError> {
        self.query_in_txn(query, 0).await
    }

    /// Runs DQL `query` continuing the transaction identified by `start_ts`
    /// (e.g. the `start_ts` carried in a prior call's returned
    /// [`DqlResponse::txn`]) rather than starting a fresh one — the mechanism
    /// that lets a caller read its own uncommitted writes before issuing
    /// [`Self::commit_or_abort`]. Pass `0` to let the server assign a new
    /// transaction, same as [`Self::query`].
    ///
    /// # Errors
    /// Returns [`DgraphClientError::NotReady`] if the transport could not be
    /// readied for the call, or [`DgraphClientError::Rpc`] if the server
    /// rejected the query (a malformed DQL string, an aborted transaction,
    /// ...).
    pub async fn query_in_txn(
        &mut self,
        query: impl Into<String>,
        start_ts: u64,
    ) -> Result<DqlResponse, DgraphClientError> {
        let request = DqlRequest {
            start_ts,
            query: query.into(),
            ..Default::default()
        };
        self.call::<DqlRequest, DqlResponse>(request, "/api.Dgraph/Query", "Query")
            .await
    }

    /// Applies `mutation` inside the transaction identified by `start_ts`
    /// (`0` starts a fresh one), optionally committing it immediately via
    /// `commit_now`.
    ///
    /// DGraph's `api.proto` has no standalone `Mutate` RPC in this server
    /// version — a mutation is a [`DqlRequest`] whose `mutations`/
    /// `commit_now` fields are populated and whose `query` is empty, sent
    /// over the same `/api.Dgraph/Query` wire method `Self::query` uses (see
    /// `Request.mutations`/`Request.commit_now` in `proto/api.proto`). This
    /// method is kept distinct from [`Self::query`] — and labeled `"Mutate"`
    /// in any [`DgraphClientError`] it returns — because callers reason about
    /// "run a query" and "apply a write" as different operations even though
    /// they share a wire path.
    ///
    /// When `commit_now` is `false`, the transaction stays open: inspect the
    /// returned [`DqlResponse::txn`] for `start_ts`/`keys`/`preds` to
    /// continue it via [`Self::query_in_txn`]/another `mutate` call, then
    /// finalize it with [`Self::commit_or_abort`].
    ///
    /// # Errors
    /// Returns [`DgraphClientError::NotReady`] if the transport could not be
    /// readied for the call, or [`DgraphClientError::Rpc`] if the server
    /// rejected the mutation (malformed N-Quads/JSON, an aborted
    /// transaction, ...).
    pub async fn mutate(
        &mut self,
        mutation: Mutation,
        start_ts: u64,
        commit_now: bool,
    ) -> Result<DqlResponse, DgraphClientError> {
        let request = DqlRequest {
            start_ts,
            mutations: vec![mutation],
            commit_now,
            ..Default::default()
        };
        self.call::<DqlRequest, DqlResponse>(request, "/api.Dgraph/Query", "Mutate")
            .await
    }

    /// Finalizes the transaction described by `txn` via the `CommitOrAbort`
    /// RPC — DGraph reads `txn.aborted` to decide whether to commit or roll
    /// back, returning the server's final [`TxnContext`] (e.g. with
    /// `commit_ts` populated on a successful commit, or `aborted: true`
    /// echoed back on a rollback/lost race).
    ///
    /// # Errors
    /// Returns [`DgraphClientError::NotReady`] if the transport could not be
    /// readied for the call, or [`DgraphClientError::Rpc`] if the server
    /// rejected the request (e.g. `txn.start_ts` refers to an
    /// already-finalized or unknown transaction).
    pub async fn commit_or_abort(
        &mut self,
        txn: TxnContext,
    ) -> Result<TxnContext, DgraphClientError> {
        self.call::<TxnContext, TxnContext>(txn, "/api.Dgraph/CommitOrAbort", "CommitOrAbort")
            .await
    }

    /// Shared unary-RPC plumbing every `/api.Dgraph/<rpc>` call site above
    /// goes through: readies the transport, wraps `message` in a
    /// [`tonic::Request`], and issues it against `path` via
    /// [`Grpc::unary`] using a [`ProstCodec`] parameterized on the
    /// method's request/response types.
    async fn call<Enc, Dec>(
        &mut self,
        message: Enc,
        path: &'static str,
        rpc: &'static str,
    ) -> Result<Dec, DgraphClientError>
    where
        Enc: Message + Send + 'static,
        Dec: Message + Default + Send + 'static,
    {
        self.inner
            .ready()
            .await
            .map_err(|source| DgraphClientError::NotReady {
                rpc,
                source: source.into(),
            })?;

        let request = Request::new(message);
        let path = PathAndQuery::from_static(path);
        let codec = ProstCodec::<Enc, Dec>::default();

        self.inner
            .unary(request, path, codec)
            .await
            .map(|response| response.into_inner())
            .map_err(|source| DgraphClientError::Rpc { rpc, source })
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

    /// A `Mutation`/`TxnContext` round-trip through `prost::Message`, proving
    /// `build.rs`'s codegen produced usable types for the `Query`/`Mutate`/
    /// `CommitOrAbort` call sites (mirrors `operation_message_encodes_and_decodes`
    /// above for `Alter`'s type).
    #[test]
    fn mutation_and_txn_context_messages_encode_and_decode() {
        let mutation = Mutation {
            set_nquads: b"_:n <hylla_client_test_value> \"hi\" .".to_vec(),
            commit_now: true,
            ..Default::default()
        };
        let mut buf = Vec::new();
        mutation.encode(&mut buf).expect("encode mutation");
        let decoded = Mutation::decode(buf.as_slice()).expect("decode mutation");
        assert_eq!(decoded.set_nquads, mutation.set_nquads);
        assert!(decoded.commit_now);

        let txn = TxnContext {
            start_ts: 7,
            keys: vec!["k1".to_string()],
            preds: vec!["p1".to_string()],
            ..Default::default()
        };
        let mut buf = Vec::new();
        txn.encode(&mut buf).expect("encode txn context");
        let decoded = TxnContext::decode(buf.as_slice()).expect("decode txn context");
        assert_eq!(decoded.start_ts, 7);
        assert_eq!(decoded.keys, vec!["k1".to_string()]);
        assert_eq!(decoded.preds, vec!["p1".to_string()]);
    }

    /// dgraph tier: proves a plain read-only `Query` RPC round-trips against
    /// a real DGraph — valid even against an otherwise-empty database, so it
    /// exercises the `Query` call site independent of any mutation. Skipped
    /// on the fast unit tier via `#[ignore]`. Run with:
    /// `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
    /// (Docker must be up).
    #[tokio::test]
    #[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
    async fn query_round_trips_against_real_dgraph() {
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

        let response = client
            .query("{ q(func: has(dgraph.type)) { count(uid) } }")
            .await
            .expect("Query rpc should succeed against a live dgraph");

        assert!(
            !response.json.is_empty(),
            "a well-formed DQL query should return a non-empty JSON payload"
        );
    }

    /// dgraph tier: proves `Mutate` (a `Query`-shaped `Request` carrying
    /// `mutations`) followed by `CommitOrAbort` followed by a `Query`
    /// observes the write — the full write-then-read round trip this unit's
    /// acceptance requires. Skipped on the fast unit tier via `#[ignore]`.
    /// Run with:
    /// `cargo nextest run -p hylla-storage-dgraph --run-ignored ignored-only`
    /// (Docker must be up).
    #[tokio::test]
    #[ignore = "needs Docker: starts a real dgraph/standalone:v25.3.5 container"]
    async fn mutate_commit_then_query_observes_the_write_against_real_dgraph() {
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

        // Mutate without committing yet, so `commit_or_abort` (rather than
        // `commit_now`) is what finalizes the write — exercising all three
        // RPCs (`Query`-as-mutate, `CommitOrAbort`, `Query`-as-read)
        // distinctly.
        let mutation = Mutation {
            set_nquads: b"_:n <hylla_client_query_test_value> \"round-trip works\" .".to_vec(),
            ..Default::default()
        };
        let mutate_response = client
            .mutate(mutation, 0, false)
            .await
            .expect("mutate (Query rpc with mutations) should succeed");
        let txn = mutate_response
            .txn
            .expect("a non-committed mutation response carries an open TxnContext");
        assert!(!txn.aborted, "a fresh mutation must not already be aborted");

        let committed = client
            .commit_or_abort(txn)
            .await
            .expect("commit_or_abort should succeed");
        assert!(
            !committed.aborted,
            "committing an unconflicted fresh transaction must not abort"
        );
        assert!(
            committed.commit_ts > 0,
            "a successful commit assigns a non-zero commit_ts"
        );

        let query_response = client
            .query(
                "{ q(func: has(hylla_client_query_test_value)) { hylla_client_query_test_value } }",
            )
            .await
            .expect("Query rpc should succeed after commit");
        let json = String::from_utf8_lossy(&query_response.json);
        assert!(
            json.contains("round-trip works"),
            "committed mutation should be visible to a subsequent query, got: {json}"
        );
    }
}
