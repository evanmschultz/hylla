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

pub mod apply;
pub mod artifact;
pub mod client;
pub mod dql;
pub mod reads;
pub mod retry;
pub mod schema;
pub mod search;

pub use apply::DgraphError;
pub use client::{DgraphClient, DgraphClientError};

/// The DGraph-backed storage adapter — the second backend behind
/// [`hylla_storage::Storage`] (SPEC "ONE trait, BOTH adapters"). Holds a
/// template [`DgraphClient`] that every write/read path clones for its own
/// use rather than sharing one instance behind a lock: its RPC methods take
/// `&mut self` (the underlying `tonic::client::Grpc` requires exclusive
/// access per in-flight call), but [`DgraphClient`] is cheaply `Clone` (see
/// that type's doc comment), so cloning it per call gives each caller its
/// own exclusive handle onto the SAME underlying connection instead of
/// forcing every concurrent caller through one process-wide mutex. This is
/// load-bearing for correctness, not just throughput: two overlapping
/// `apply()` calls must be able to open two genuinely concurrent DGraph
/// transactions so this crate's abort-then-retry machinery (`apply.rs`) is
/// exercised by a real DGraph-level write-write conflict rather than being
/// serialized away at the client layer.
///
/// Built up incrementally across Wave 6 units the same way
/// `hylla-storage-turso::TursoStorage` was: this unit (`dgraph-apply`) lands
/// `apply`/artifact CRUD as inherent `async fn`s; a later unit
/// (`dgraph-reads+search`) adds the remaining reads/search methods before a
/// single `impl Storage for DgraphStorage` block is written.
pub struct DgraphStorage {
    pub(crate) client: DgraphClient,
}

impl DgraphStorage {
    /// Wraps an already-constructed [`DgraphClient`] as this adapter's
    /// template — every call clones it (see the struct doc).
    pub fn new(client: DgraphClient) -> Self {
        Self { client }
    }

    /// Idempotently applies [`schema::SCHEMA_DQL`] via a cloned client's
    /// `Alter` RPC. Safe to call on an already-initialized DGraph instance.
    ///
    /// # Errors
    /// Propagates [`DgraphClientError`] from the underlying `Alter` RPC.
    pub async fn ensure_schema(&self) -> Result<(), DgraphClientError> {
        let mut client = self.client.clone();
        schema::ensure_schema(&mut client).await
    }
}

/// Converts this crate's write-side error type into the storage-port's typed
/// errors, preserving the variants callers can meaningfully branch on
/// (`ArtifactNotFound`, `Validation`) and wrapping everything else opaquely
/// in `Backend` — mirrors
/// `hylla_storage_turso::TursoError`'s identical `From` impl one-for-one
/// (see that impl's doc comment). [`DgraphError`] carries no `NodeNotFound`
/// variant of its own (that promotion happens at `Storage::get_node`'s own
/// call site below, since the inherent `DgraphStorage::get_node` returns
/// `Ok(None)` rather than a typed not-found error — see `reads.rs`'s doc
/// comment on that method).
impl From<DgraphError> for hylla_storage::StorageError {
    fn from(err: DgraphError) -> Self {
        match err {
            DgraphError::ArtifactNotFound(r) => hylla_storage::StorageError::ArtifactNotFound(r),
            DgraphError::Validation(e) => hylla_storage::StorageError::Validation(e),
            other => hylla_storage::StorageError::Backend(Box::new(other)),
        }
    }
}

/// Wires every inherent method this crate's prior units (`client`, `schema`,
/// `apply`, `artifact`) and this unit (`reads`, `search`) already built into
/// the single [`hylla_storage::Storage`] port every consumer programs
/// against — mirrors `hylla_storage_turso`'s identical closing `impl Storage`
/// block one-for-one (see that crate's `lib.rs` doc comment for why this is
/// "mechanical delegation" written once here rather than duplicated per
/// module). `dep_drift` has no dedicated write path in this adapter yet (see
/// that crate's own identical caveat), so it honestly reports "nothing
/// tracked yet" via an empty `Vec`. `vector` returns `None`: this adapter
/// backs no dedicated vector index (SPEC-open "vector-index home" question;
/// DGraph's own vector-similarity index is a v25 feature this MVP unit does
/// not wire), and [`hylla_storage::Storage::vector`]'s doc comment is
/// exactly the contract for a capability an adapter does not back — callers
/// must check `Some`/`None` rather than assume every adapter supports it.
#[async_trait::async_trait]
impl hylla_storage::Storage for DgraphStorage {
    async fn ensure_schema(&self) -> Result<(), hylla_storage::StorageError> {
        DgraphStorage::ensure_schema(self)
            .await
            .map_err(|e| hylla_storage::StorageError::Backend(Box::new(e)))
    }

    async fn upsert_artifact(
        &self,
        r: &hylla_model::ArtifactRef,
        m: &hylla_storage::ArtifactMeta,
    ) -> Result<(), hylla_storage::StorageError> {
        DgraphStorage::upsert_artifact(self, r, m)
            .await
            .map_err(hylla_storage::StorageError::from)
    }

    async fn get_artifact(
        &self,
        r: &hylla_model::ArtifactRef,
    ) -> Result<hylla_storage::ArtifactMeta, hylla_storage::StorageError> {
        DgraphStorage::get_artifact(self, r)
            .await
            .map_err(hylla_storage::StorageError::from)
    }

    async fn delete_artifact(
        &self,
        r: &hylla_model::ArtifactRef,
    ) -> Result<(), hylla_storage::StorageError> {
        DgraphStorage::delete_artifact(self, r)
            .await
            .map_err(hylla_storage::StorageError::from)
    }

    async fn list_artifacts(
        &self,
    ) -> Result<
        Vec<(hylla_model::ArtifactRef, hylla_storage::ArtifactMeta)>,
        hylla_storage::StorageError,
    > {
        DgraphStorage::list_artifacts(self)
            .await
            .map_err(hylla_storage::StorageError::from)
    }

    async fn apply(
        &self,
        cs: hylla_model::ChangeSet,
    ) -> Result<hylla_model::ApplyReport, hylla_storage::StorageError> {
        DgraphStorage::apply(self, cs)
            .await
            .map_err(hylla_storage::StorageError::from)
    }

    async fn get_node(
        &self,
        scope: &hylla_model::Scope,
        id: &hylla_model::NodeId,
    ) -> Result<hylla_model::Node, hylla_storage::StorageError> {
        match DgraphStorage::get_node(self, scope, id).await {
            Ok(Some(node)) => Ok(node),
            Ok(None) => Err(hylla_storage::StorageError::NodeNotFound {
                scope: scope.clone(),
                id: id.clone(),
            }),
            Err(e) => Err(hylla_storage::StorageError::from(e)),
        }
    }

    fn nodes(
        &self,
        q: hylla_model::NodeQuery,
    ) -> futures::stream::BoxStream<'_, Result<hylla_model::Node, hylla_storage::StorageError>>
    {
        Box::pin(futures::StreamExt::map(
            DgraphStorage::nodes(self, q),
            |r| r.map_err(hylla_storage::StorageError::from),
        ))
    }

    async fn nodes_page(
        &self,
        q: hylla_model::NodeQuery,
        limit: std::num::NonZeroU32,
        after: Option<hylla_model::Cursor>,
    ) -> Result<hylla_model::Page<hylla_model::Node>, hylla_storage::StorageError> {
        DgraphStorage::nodes_page(self, q, limit, after)
            .await
            .map_err(hylla_storage::StorageError::from)
    }

    fn edges(
        &self,
        q: hylla_model::EdgeQuery,
    ) -> futures::stream::BoxStream<'_, Result<hylla_model::Edge, hylla_storage::StorageError>>
    {
        Box::pin(futures::StreamExt::map(
            DgraphStorage::edges(self, q),
            |r| r.map_err(hylla_storage::StorageError::from),
        ))
    }

    async fn edges_page(
        &self,
        q: hylla_model::EdgeQuery,
        limit: std::num::NonZeroU32,
        after: Option<hylla_model::Cursor>,
    ) -> Result<hylla_model::Page<hylla_model::Edge>, hylla_storage::StorageError> {
        DgraphStorage::edges_page(self, q, limit, after)
            .await
            .map_err(hylla_storage::StorageError::from)
    }

    async fn dep_drift(
        &self,
        _r: &hylla_model::ArtifactRef,
    ) -> Result<Vec<hylla_model::DriftFinding>, hylla_storage::StorageError> {
        Ok(Vec::new())
    }

    async fn search(
        &self,
        q: hylla_model::SearchQuery,
    ) -> Result<hylla_model::Page<hylla_model::SearchHit>, hylla_storage::StorageError> {
        DgraphStorage::search(self, q).await.map_err(|e| match e {
            search::SearchError::Dgraph(d) => hylla_storage::StorageError::from(d),
            other => hylla_storage::StorageError::Backend(Box::new(other)),
        })
    }

    fn vector(&self) -> Option<&dyn hylla_storage::VectorIndex> {
        None
    }
}
