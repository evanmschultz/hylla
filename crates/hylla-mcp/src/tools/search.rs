//! `hylla_search` — the search-first MCP tool: keyword or
//! vector search over the graph, scope-filtered server-side.
//!
//! This is a thin `#[tool]` wrapper over `hylla-search` — it does not
//! reimplement ranking or the imports facet (both already live there), it only
//! translates the wire-shaped [`SearchParams`](crate::tools::search::SearchParams) into a retrieval call and drops
//! any hit the caller's [`crate::ScopeBinding`] does not permit before
//! returning. Absent `mode` selects snapshot-pinned weighted keyword
//! retrieval; vector mode selects [`hylla_search::meaning_search`] and mixed
//! mode [`hylla_search::mixed_page`], whose index is HEAD-only and unpaged —
//! hence the guard that refuses rather than silently widens. A meaning search
//! that cannot run answers with keyword hits marked
//! [`SearchOutput::limited`](crate::tools::search::SearchOutput::limited).
//!
//! This module also defines [`ToolError`](crate::tools::search::ToolError) and
//! [`parse_node_id`](crate::tools::search::parse_node_id), shared by
//! every sibling `tools::*` module in this crate — collecting them here
//! (rather than duplicating per file) keeps the "every tool's error
//! ultimately becomes one `rmcp::ErrorData`" conversion in exactly one
//! place.

use futures::StreamExt;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;
use crate::authority::{VersionPin, VersionRange};

/// Every tool method in this crate ultimately fails with one of these —
/// collected here rather than per-file so the final `Into<rmcp::ErrorData>`
/// conversion lives in exactly one place. `#[error(transparent)]` variants
/// wrap a lower crate's own typed error (never string-matched further up);
/// the remaining variants are conditions only a tool body itself can detect
/// (an id built from malformed request input, a scope-filtered result).
#[derive(Debug, thiserror::Error)]
pub(crate) enum ToolError {
    /// A `hylla-storage` call failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    /// A `hylla-search` projection call failed.
    #[error(transparent)]
    Search(#[from] hylla_search::SearchError),
    /// Embedding a caller's query text failed. Surfaced UNCHANGED: the
    /// resummarize/split/reject fallback governs CONTENT nodes, and
    /// rewriting what the user asked for is not a recovery.
    #[error(transparent)]
    Llm(#[from] hylla_llm::LlmError),
    /// Vector retrieval cannot honour one of the caller's request inputs. The
    /// vector capability is HEAD-only and unpaged, so a historical pin, a
    /// carried diff window or a resume cursor could only be silently dropped —
    /// the input-was-ignored half of NO SILENT CAPS. The refused
    /// input travels as the [`VectorRefusal`] itself: a caller BRANCHES on it,
    /// never on a substring of the rendered sentence.
    #[error("vector mode cannot honour `{}` — {}", .refusal.param(), .refusal.why())]
    VectorModeUnsupported {
        /// Which inventoried input was refused.
        refusal: VectorRefusal,
    },
    /// A vector search over an artifact whose latest ingest was structural-only.
    /// It has no embeddings, so an empty answer would read as
    /// "nothing matches" when nothing COULD match.
    #[error(
        "`{artifact}` was ingested structural-only: it has no embeddings, so vector search cannot \
         answer. Use keyword search, or ingest it again with embeddings."
    )]
    StructuralOnlyArtifact {
        /// The artifact@branch that was asked.
        artifact: String,
    },
    /// The caller's [`crate::ScopeBinding`] rejected a write or a listed
    /// tool call.
    #[error(transparent)]
    Scope(#[from] crate::McpError),
    /// A node was found but its `kind`/`language` is not visible under the
    /// caller's scope binding — the scope gate requires this to look like "not
    /// found", not to leak the node's existence/kind.
    #[error("node `{id}` is not visible under the current scope binding")]
    NodeNotVisible {
        /// The id that was looked up.
        id: String,
    },
    /// A caller-supplied bound (`max_hops`, `limit`) was zero — every such
    /// bound in this crate's tools is a required, explicit, strictly-positive
    /// cap (NO SILENT CAPS: a bound must be a real limit, not a
    /// degenerate no-op one).
    #[error("`{field}` must be greater than zero")]
    ZeroBound {
        /// Which param was zero.
        field: &'static str,
    },
    /// A query setting — a stored row or this call's override — is outside its
    /// declared domain, or names no known key.
    #[error(transparent)]
    QuerySetting(#[from] crate::query_settings::QuerySettingError),
    /// A HEAD-only index cannot prove its hits belong to the pinned publication.
    #[error("the published graph changed during vector retrieval; the result is stale")]
    StalePublication,
    /// Open vector rows can include an ingest the publisher has not released.
    #[error("an ingest is being stored; search by keyword, or ask again later")]
    PendingIngest,
    /// The vector index joins open rows, including unaccepted edits.
    #[error(
        "an edit of this graph is open; search by keyword, or ask again when it is accepted or dropped"
    )]
    OpenEdit,
    /// No active ingest or edit accounts for the newer rows.
    #[error(
        "rows newer than the published graph are stored and nothing is publishing them; search by keyword; an orch or the developer must inspect the graph"
    )]
    UnpublishedRows,
    /// A `hylla_search` request whose `mode` and `k` do not form a search,
    /// named so the caller can fix it.
    #[error("hylla_search refused: {reason}")]
    SearchInvalid {
        /// What to change.
        reason: &'static str,
    },
    /// A `hylla_query` request whose parts do not form a query, named so the
    /// caller can fix it.
    #[error("hylla_query refused: {reason}")]
    QueryInvalid {
        /// What to change.
        reason: &'static str,
    },
    /// A vector or mixed search reached a server that cannot embed the query.
    #[error(transparent)]
    EmbeddingUnavailable(#[from] crate::EmbeddingUnavailable),
}

impl From<ToolError> for rmcp::ErrorData {
    /// [`ToolError::Scope`] already carries a precise named variant tag
    /// via [`crate::McpError`]'s own conversion — reused verbatim rather than
    /// flattened, so a client that branches on `data.hylla_error` still sees
    /// `out-of-scope-write`/`tool-not-enabled`/`filtered-cycle-detected`
    /// exactly as [`crate::McpError`] defines them. A vector refusal carries
    /// its own tag plus the refused wire param, because an MCP client sits
    /// behind JSON and would otherwise have nothing but the rendered sentence
    /// to branch on. Every other variant maps to a generic internal error:
    /// none of them are a case a well-behaved client should
    /// retry-with-different-input, unlike the tagged ones.
    fn from(err: ToolError) -> Self {
        match err {
            ToolError::Scope(inner) => inner.into(),
            ToolError::Storage(
                source @ hylla_storage::StorageError::IngestPayloadVersionUnsupported { .. },
            ) => rmcp::ErrorData::invalid_params(source.to_string(), None),
            ToolError::StalePublication => rmcp::ErrorData::internal_error(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "stale-publication" })),
            ),
            ToolError::EmbeddingUnavailable(unavailable) => unavailable.error_data(),
            ToolError::VectorModeUnsupported { refusal } => rmcp::ErrorData::invalid_params(
                ToolError::VectorModeUnsupported { refusal }.to_string(),
                Some(serde_json::json!({
                    "hylla_error": "vector-mode-unsupported",
                    "refused_param": refusal.param(),
                })),
            ),
            ToolError::PendingIngest | ToolError::OpenEdit | ToolError::UnpublishedRows => {
                rmcp::ErrorData::invalid_params(err.to_string(), None)
            }
            err @ ToolError::StructuralOnlyArtifact { .. } => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "structural-only-artifact" })),
            ),
            ToolError::QuerySetting(
                ref inner @ (crate::query_settings::QuerySettingError::UnknownKey {
                    ref key, ..
                }
                | crate::query_settings::QuerySettingError::OutOfDomain {
                    ref key, ..
                }),
            ) => {
                let data =
                    serde_json::json!({ "hylla_error": "invalid-query-setting", "key": key });
                rmcp::ErrorData::invalid_params(inner.to_string(), Some(data))
            }
            err @ (ToolError::QueryInvalid { .. } | ToolError::SearchInvalid { .. }) => {
                rmcp::ErrorData::invalid_params(
                    err.to_string(),
                    Some(serde_json::json!({ "hylla_error": "invalid-query" })),
                )
            }
            ToolError::Search(
                inner @ (hylla_search::SearchError::EmptyQuery
                | hylla_search::SearchError::NoWeightedLeg
                | hylla_search::SearchError::GraphSeedsNeedTextLeg
                | hylla_search::SearchError::UnsupportedKeywordInput { .. }),
            ) => rmcp::ErrorData::invalid_params(
                inner.to_string(),
                Some(serde_json::json!({ "hylla_error": "invalid-query" })),
            ),
            other => rmcp::ErrorData::internal_error(other.to_string(), None),
        }
    }
}

/// Resolves a tool's wire authority args into a concrete [`crate::BoundedRead`],
/// enforcing the per-spawn binding (AC1–AC5). The ONE entry EVERY primary read
/// tool (`hylla_search`/`node_full`/`graph_nav`/`imports_find`) funnels through,
/// so the artifact/branch/pin gate is resolved IDENTICALLY everywhere — a
/// per-tool re-implementation would let one tool's clamp drift from another's.
///
/// `version_pin`/`version_range` arrive as their canonical CLI/wire spelling
/// (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`; range
/// `<lower>..<upper>`) — a `String`, not the adjacently-tagged [`VersionPin`]
/// object, because the request DTOs derive `JsonSchema` and `VersionPin` does
/// NOT (its schema derive would live in `authority.rs`, outside this unit's
/// file scope); the `FromStr` spelling is the SAME contract lagom mints a pin
/// from. A malformed spelling is a fail-loud [`crate::McpError::AuthorityMissing`]
/// BEFORE any storage touch (AC6). `artifact_id` + `branch` are schema-mandatory
/// on every request struct; `resolve_bounded_read` then enforces empty-id /
/// unresolvable-pin / range-over-pin / binding-mismatch (AC1–AC5).
///
/// An ABSENT pin is the latest snapshot this caller may read: a query
/// carrying no temporal information asks for the open windows, and needs no
/// field to say so. Unbound, that is `@LATEST`. A bound spawn gets its
/// binding's own pin — the ceiling it could never read past anyway — so an
/// absent pin never widens a spawn's read and never refuses naming a snapshot
/// the caller did not ask for.
impl HyllaServer {
    pub(crate) async fn resolve_authority(
        &self,
        artifact_id: String,
        branch: String,
        version_pin: Option<&str>,
        version_range: Option<&str>,
    ) -> Result<crate::BoundedRead, ToolError> {
        let binding = self.scope().authority.as_ref();
        if self.scope().published_graph {
            return Ok(crate::authority_gate::resolve_published_graph(
                &artifact_id,
                &branch,
                version_pin,
                version_range,
                binding,
                self.storage(),
            )
            .await?);
        }
        let pin =
            match version_pin {
                None => binding.map_or(VersionPin::Latest, |b| b.version_pin.clone()),
                Some(spelled) => spelled.parse::<VersionPin>().map_err(|e| {
                    crate::McpError::AuthorityMissing {
                        detail: e.to_string(),
                    }
                })?,
            };
        let range = version_range
            .map(str::parse::<VersionRange>)
            .transpose()
            .map_err(|e| crate::McpError::AuthorityMissing {
                detail: e.to_string(),
            })?;
        let bounded = crate::resolve_bounded_read(
            Some(artifact_id),
            Some(branch),
            Some(pin),
            range,
            binding,
            self.storage(),
        )
        .await?;
        Ok(bounded)
    }

    /// Refuses a vector read of an artifact whose latest ingest was
    /// structural-only. An artifact with no metadata row has had no ingest
    /// that could have labelled it, so it passes.
    pub(crate) async fn refuse_structural_only(
        &self,
        artifact: &hylla_model::ArtifactRef,
    ) -> Result<(), ToolError> {
        match self.storage().get_artifact(artifact).await {
            Ok(meta) if meta.structural_only => Err(ToolError::StructuralOnlyArtifact {
                artifact: artifact.to_string(),
            }),
            Ok(_) | Err(hylla_storage::StorageError::ArtifactNotFound(_)) => Ok(()),
            Err(other) => Err(other.into()),
        }
    }

    /// Vector rows follow the open graph, which can advance before publication.
    /// Both must match the call's snapshot before and after retrieval.
    pub(crate) async fn ensure_same_publication(
        &self,
        bounded: &crate::BoundedRead,
    ) -> Result<(), ToolError> {
        if self.scope().published_graph {
            // An ingest abandoned or an edit opened and dropped between checks can escape (card b50884b1-c771-46c5-8a6c-09dbecdd4fd7).
            let artifact = &bounded.artifact_ref;
            let scope = hylla_model::Scope::Artifact(artifact.clone());
            let high = self.storage().high_water(&scope).await?;
            let meta = self.storage().get_artifact(artifact).await?;
            if hylla_model::SnapshotPredicate::At(meta.latest_version) != bounded.at {
                return Err(ToolError::StalePublication);
            }
            // A deletion advances only an end; an unchanged publication advances neither.
            if high.value() > meta.latest_version.value() {
                if self.storage().ingest_is_applied(artifact).await? {
                    return Err(ToolError::PendingIngest);
                }
                if self.storage().working_band_state(artifact).await?.is_some() {
                    return Err(ToolError::OpenEdit);
                }
                if self.storage().get_artifact(artifact).await?.latest_version
                    != meta.latest_version
                {
                    return Err(ToolError::StalePublication);
                }
                return Err(ToolError::UnpublishedRows);
            }
        }
        Ok(())
    }

    /// True when `bounded` reads the artifact's HEAD — the only pin the vector
    /// index can answer. Graph readers compare publication metadata. For other
    /// readers, re-resolve `@LATEST` through the one authority path, so a
    /// pin that already names HEAD passes. A bound spawn whose ceiling sits below
    /// HEAD is refused HEAD by that path, which answers this question: not HEAD.
    pub(crate) async fn reads_head(
        &self,
        artifact_id: String,
        branch: String,
        bounded: &crate::BoundedRead,
    ) -> Result<bool, ToolError> {
        match self.check_vector_head(artifact_id, branch, bounded).await {
            Err(ToolError::Scope(crate::McpError::SnapshotBoundExceeded { .. })) => Ok(false),
            result => result,
        }
    }

    /// Search preserves a bound spawn's precise ceiling refusal on the wire.
    async fn check_vector_head(
        &self,
        artifact_id: String,
        branch: String,
        bounded: &crate::BoundedRead,
    ) -> Result<bool, ToolError> {
        if self.scope().published_graph {
            self.ensure_same_publication(bounded).await?;
            return Ok(true);
        }
        let head = self
            .resolve_authority(artifact_id, branch, Some("@LATEST"), None)
            .await?;
        Ok(head.at == bounded.at)
    }
}

/// Reads the single node `id` AS OF `at` within `scope` — the snapshot-bounded
/// replacement for [`hylla_storage::Storage::get_node`] (HEAD-only) every
/// authority-gated read uses so the pin actually bounds the row returned (AC3).
///
/// Why a stream+filter, not an indexed point read: the storage trait exposes NO
/// id filter on the snapshot-honoring `nodes` stream AND NO snapshot arg on
/// `get_node`, so the only way to read the row whose window contains a PINNED
/// snapshot (incl. a historical row a later edit closed) is to drain `nodes`
/// under the `At` predicate + bound scope and match the id.
///
/// STORAGE owns the band rule; this helper carries no band test of its own and
/// answers exactly what the node read yields for `at`. A committed `At`
/// excludes the scaled in-flight overlay yet deliberately KEEPS legacy band-0
/// raw committed content; a working `At` resolves that session's overlay; the
/// inequality comparators are committed-only. A Rust-side `is_working` test
/// cannot express that split — it is redundant where it agrees and drops the
/// legacy raw rows storage keeps where it does not. `NodeNotFound` when nothing
/// matches — a node that does not YET exist at the pin is correctly invisible
/// (pin-N-cannot-see-N+1).
pub(crate) async fn read_node_at(
    storage: &dyn hylla_storage::Storage,
    scope: &hylla_model::Scope,
    id: &hylla_model::NodeId,
    at: hylla_model::SnapshotPredicate,
) -> Result<hylla_model::Node, ToolError> {
    let mut stream = storage.nodes(hylla_model::NodeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(at),
        ..Default::default()
    });
    while let Some(node) = stream.next().await {
        let node = node?;
        if &node.core.id == id {
            return Ok(node);
        }
    }
    Err(hylla_storage::StorageError::NodeNotFound {
        scope: scope.clone(),
        id: id.clone(),
    }
    .into())
}

/// Converts a wire-supplied raw id string into a [`hylla_model::NodeId`].
///
/// `NodeId` derives `Deserialize` as a transparent newtype over a
/// `smol_str::SmolStr` (no extra validation happens there — any string is
/// a well-formed `SmolStr`), so round-tripping through `serde_json` is the
/// only public way to build one from an already-formed id string (the other
/// public constructor, `NodeIdBuilder`, composes a *new* id from segments,
/// which is not what a tool receiving an existing id from a prior
/// search/nav result needs). This can never actually fail given that
/// contract, hence the `expect` rather than a fallible signature every
/// caller would have to thread through for no reachable error case.
pub(crate) fn parse_node_id(raw: impl Into<String>) -> hylla_model::NodeId {
    serde_json::from_value(serde_json::Value::String(raw.into()))
        .expect("NodeId's Deserialize is a validation-free newtype over a String")
}

/// True if `kind`/`language` pass `scope`'s gates — the shared scope-result
/// filter every tool in this crate applies to whatever it read before
/// returning it.
pub(crate) fn visible(scope: &crate::ScopeBinding, kind: &str, language: Option<&str>) -> bool {
    scope.allows_kind(kind) && language.is_none_or(|l| scope.allows_language(l))
}

/// Preserves the established production search contract when older callers
/// omit the new activation switch; only an explicit `false` disables telemetry.
const fn reinforce_by_default() -> bool {
    true
}

/// Vector-retrieval selection for `hylla_search`, the older spelling of
/// `"mode": "vector"` with `k` beside it.
///
/// `k` is a REQUIRED plain `u32` with no serde default: a neighbour count is
/// the caller's explicit bound, and a defaulted one would be exactly the
/// forbidden silent cap. Positivity is enforced in the tool body
/// against [`ToolError::ZeroBound`], matching the crate's other bounds, so the
/// wire type stays a plain integer.
///
/// `deny_unknown_fields`: a misspelled inner key must be loud, never a
/// silently-dropped tuning knob the caller believes it set.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorMode {
    /// Nearest-neighbour count to retrieve. Strictly positive.
    pub k: u32,
}

/// A retrieval mode by name, as the board's search names its modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchModeName {
    /// Keyword retrieval, paged: the default.
    Keyword,
    /// Nearest neighbours by meaning; needs `k`.
    Vector,
    /// Keyword and meaning side by side, fused into one ranked page; needs
    /// `k`.
    Mixed,
}

/// `hylla_search`'s `mode`: a name, or the older `{"k": n}` for vector.
///
/// Read by hand rather than as an untagged enum, so a bad value is refused
/// naming what is wrong in it (an unknown name, a missing or unknown key)
/// instead of "matches no variant".
#[derive(Debug, JsonSchema)]
#[serde(untagged)]
pub enum SearchMode {
    /// `keyword`, `vector` or `mixed`; vector and mixed take `k` beside it.
    Named(SearchModeName),
    /// Vector search for `k` neighbours.
    Vector(VectorMode),
}

impl<'de> Deserialize<'de> for SearchMode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match serde_json::Value::deserialize(deserializer)? {
            name @ serde_json::Value::String(_) => SearchModeName::deserialize(name)
                .map(Self::Named)
                .map_err(D::Error::custom),
            object @ serde_json::Value::Object(_) => VectorMode::deserialize(object)
                .map(Self::Vector)
                .map_err(D::Error::custom),
            other => Err(D::Error::custom(format!(
                "`mode` is `keyword`, `vector`, `mixed` or {{\"k\": n}}, not {other}"
            ))),
        }
    }
}

/// The search `mode` and `k` name together, as the core reads them.
fn plan(mode: Option<&SearchMode>, k: Option<u32>) -> Result<hylla_search::SearchPlan, ToolError> {
    let mode = mode.map(|mode| match mode {
        SearchMode::Named(name) => hylla_search::ModeRequest::Named(match name {
            SearchModeName::Keyword => hylla_search::SearchModeName::Keyword,
            SearchModeName::Vector => hylla_search::SearchModeName::Vector,
            SearchModeName::Mixed => hylla_search::SearchModeName::Mixed,
        }),
        SearchMode::Vector(VectorMode { k }) => hylla_search::ModeRequest::VectorK(*k),
    });
    hylla_search::SearchPlan::of(mode, k).map_err(|error| match error {
        hylla_search::PlanError::ZeroK { field } => ToolError::ZeroBound { field },
        hylla_search::PlanError::Unfit(reason) => ToolError::SearchInvalid { reason },
    })
}

/// Mints [`VectorRefusal`]'s variants, its iterable inventory and its
/// description mapping from ONE list, so a variant that exists but is
/// undescribed is unrepresentable. An exhaustive `match` alone would not buy
/// this: it forces every variant to be HANDLED but offers no way to ITERATE
/// them, leaving a separately-written description list free to go stale
/// against the surface agents read.
macro_rules! vector_refusals {
    ($($variant:ident($param:literal) => $why:literal),+ $(,)?) => {
        /// A request input vector mode cannot honour. `VectorIndex::top_k`
        /// takes an embedding, a `k` and a scope and nothing else, so any of
        /// these could only be dropped while the caller believes it was
        /// honoured — the input-was-ignored half of NO SILENT CAPS. One variant
        /// per wire param, and every refusal the vector arm
        /// raises lives HERE rather than bespoke at its return site: the
        /// inventory is what makes the advertised set and the raised set
        /// provably the same.
        /// Fieldless: the VARIANT is the whole discriminator, so no caller and
        /// no raise site can pair one with a param it does not own.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum VectorRefusal {
            $(
                #[doc = $why]
                $variant,
            )+
        }

        impl VectorRefusal {
            /// Declaration-order inventory — the iterable the generated tool
            /// description is built from, never a hand-kept parallel list.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The refused wire param.
            pub const fn param(self) -> &'static str {
                match self { $(Self::$variant => $param),+ }
            }

            /// Why vector retrieval cannot honour it.
            pub const fn why(self) -> &'static str {
                match self { $(Self::$variant => $why),+ }
            }
        }
    };
}

vector_refusals! {
    Fields("fields") => "field selection is a keyword-index concept; the vector index scores whole persisted embeddings",
    Imports("imports") => "the imports facet is a reverse edge lookup, not a nearest-neighbour query",
    Language("language") => "top-k retrieval carries no language predicate; filtering after the fact would silently shrink k",
    Kind("kind") => "top-k retrieval carries no kind predicate; filtering after the fact would silently shrink k",
    VersionRange("version_range") => "an unpaged HEAD-only top-k has no window to apply a diff range to",
    Cursor("cursor") => "top-k returns one unpaged result set, so a resume cursor has nothing to resume",
    VersionPin("version_pin") => "the vector index is HEAD-only; a pin behind HEAD could only be answered from HEAD",
}

/// First inventoried input `params` carries that vector retrieval cannot
/// honour, in [`VectorRefusal::ALL`] declaration order.
///
/// Ranges over the inventory rather than testing a remembered list, and the
/// per-variant match is exhaustive: a variant added to the macro without a
/// wire test fails to compile rather than becoming a refusal nothing raises.
/// [`VectorRefusal::VersionPin`] is the one input no request alone decides —
/// only comparing the resolved pin against HEAD does — so it is raised where
/// that comparison happens.
fn refused_vector_filter(params: &SearchParams) -> Option<VectorRefusal> {
    VectorRefusal::ALL
        .iter()
        .copied()
        .find(|refusal| match refusal {
            VectorRefusal::Fields => !params.fields.is_empty(),
            VectorRefusal::Imports => params.imports.is_some(),
            VectorRefusal::Language => params.language.is_some(),
            VectorRefusal::Kind => params.kind.is_some(),
            VectorRefusal::VersionRange => params.version_range.is_some(),
            VectorRefusal::Cursor => params.cursor.is_some(),
            VectorRefusal::VersionPin => false,
        })
}

/// Wire params for `hylla_search`.
///
/// `deny_unknown_fields`: an extra/misspelled param (e.g. a caller sending
/// `cursor` back before this unit added the field, or any future typo) must
/// be a loud deserialization error, never a silently-dropped no-op field —
/// NO SILENT CAPS applies just as much to "the input you sent
/// was ignored" as it does to output truncation.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchParams {
    /// Free-text query string.
    pub query: String,
    /// Which indexed fields to match `query` against; empty means the
    /// storage adapter's default field set.
    #[serde(default)]
    pub fields: Vec<String>,
    /// Import-site facet filter: when set, this is a dedicated
    /// import-site reverse lookup, not free text.
    #[serde(default)]
    pub imports: Option<String>,
    /// Restrict to one ingested language.
    #[serde(default)]
    pub language: Option<String>,
    /// Strict structural-kind filter (exact match, e.g.
    /// `code.struct_item`): a `WHERE`-clause exclusion, never a ranking
    /// boost. Without it, a search leaves out the background kinds (lock file
    /// and package nodes); name their kind to find them.
    #[serde(default)]
    pub kind: Option<String>,
    /// Record one activation for each distinct scope-visible node served by
    /// this call. Defaults ON to preserve the production ranking-feedback
    /// contract; authority projections may pin this false for strictly
    /// non-reinforcing research.
    #[serde(default = "reinforce_by_default")]
    pub reinforce: bool,
    /// The bound artifact this search reads — MANDATORY authority: the read is
    /// artifact/branch/snapshot-pinned before any storage
    /// touch, never the old partial-pair silent widening.
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key,
    /// never a wildcard.
    pub branch: String,
    /// The snapshot pin this read is fixed at, in canonical wire spelling
    /// (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`) —
    /// resolved to a concrete committed snapshot BEFORE storage (AC1/AC2).
    /// Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>` in `version_pin`
    /// spellings); its resolved upper may never exceed the pin (AC3).
    #[serde(default)]
    pub version_range: Option<String>,
    /// Resume a previously-truncated page: the `next_cursor` a prior
    /// `hylla_search` call returned. Omit for the first page.
    #[serde(default)]
    pub cursor: Option<String>,
    /// Retrieval mode: `keyword`, `vector` or `mixed`, as the board's search
    /// names them, or the older `{"k": n}` for vector. Absent = keyword — never
    /// a defaulted `k` and never a silently-chosen mode.
    #[serde(default)]
    pub mode: Option<SearchMode>,
    /// Hits a `vector` or `mixed` search returns. Required by them, refused
    /// by keyword search, which pages.
    #[serde(default)]
    pub k: Option<u32>,
}

/// One search hit, wire-shaped (plain strings, not `hylla_model` newtypes —
/// see this crate's DTO convention: output types stay `schemars`-derivable
/// without requiring `hylla-model` to depend on `schemars` itself).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SearchHitDto {
    /// The matched node's id.
    pub id: String,
    /// Structural kind of the matched node.
    pub kind: String,
    /// Human-readable display name.
    pub name: String,
    /// Ingested language of the matched node, if applicable.
    pub language: Option<String>,
    /// Relevance score; adapter-defined scale, higher is more relevant.
    pub score: f32,
    /// True when the exploration stage placed this hit: it is here because the
    /// ranker is exploring, not because it scored. Omitted otherwise — a hit a
    /// caller cannot tell apart from a scored one is a silent cap in the other
    /// direction.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explored: Option<bool>,
    /// Mixed mode: which half found this hit, as the board's mixed search says
    /// it: one reason via `keyword`, one via `vector`, or one of each for
    /// both. Omitted in the other modes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<MatchReasonDto>,
}

/// Why a mixed hit was found.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MatchReasonDto {
    /// `keyword` or `vector`.
    pub via: String,
    /// That half's score for the hit, before fusion.
    pub score: f32,
}

/// `hylla_search` output: the scope-filtered hit page plus the storage
/// adapter's own truncation signal (NO SILENT CAPS — this tool
/// never re-truncates on top of what storage already reported).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SearchOutput {
    /// The snapshot used for this page.
    pub read_at: i64,
    /// The scope-visible hits, in ranked order.
    pub items: Vec<SearchHitDto>,
    /// True when the underlying storage page was cut short by an internal
    /// limit — reported, never silent.
    pub truncated: bool,
    /// Opaque resume token for the next page, if `truncated`.
    pub next_cursor: Option<String>,
    /// True when the operator-declared approximate vector index answered:
    /// the hits may omit true nearest neighbours and the set is never
    /// complete. False for keyword retrieval and exact vector search.
    pub approximate: bool,
    /// Set when vector or mixed mode could not run its meaning search: the
    /// hits are then keyword hits, and this says why. Omitted otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limited: Option<LimitedDto>,
}

/// Why a search answer is limited, wire-shaped from [`hylla_search::Limited`].
#[derive(Debug, Serialize, JsonSchema)]
pub struct LimitedDto {
    /// `meaning-search-failed`: the meaning search did not run, so the hits
    /// are keyword hits.
    pub reason: String,
    /// The kind of the cause: `model-unreachable` (the model server is down,
    /// refuses, or answered no vector), `declaration-broken` (no usable
    /// embedding declaration) or `no-vectors` (the store holds none).
    pub kind: String,
    /// The cause, in words.
    pub cause: String,
    /// One sentence a person reads: what failed, why, what the hits are, and
    /// the count when there is one.
    pub message: String,
    /// How many nodes have no vector yet, where the store counts it cheaply.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_embedded_yet: Option<u64>,
}

impl From<hylla_search::Limited> for LimitedDto {
    fn from(limited: hylla_search::Limited) -> Self {
        Self {
            reason: limited.reason.as_str().to_owned(),
            kind: limited.kind.as_str().to_owned(),
            cause: limited.cause,
            message: limited.message,
            not_embedded_yet: limited.not_embedded_yet,
        }
    }
}

#[tool_router(router = search_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Keyword, vector or mixed search over the graph (search-first). Keyword:
    /// the imports facet when `imports` is set,
    /// else qualified-identifier-aware keyword search — see
    /// [`hylla_search::search`] for the full ranking contract this wraps.
    /// Vector: [`hylla_search::meaning_search`]; mixed:
    /// [`hylla_search::mixed_page`]. Their refusals and keyword fallback are
    /// spelled out in the wire description because an agent predicts this
    /// tool's behaviour from that string alone.
    #[tool(
        name = "hylla_search",
        description = "Scope-filtered search over the graph. `mode` is `keyword` (the default), `vector` or `mixed`, \
                       as on the board's search. Keyword retrieval reads the requested snapshot pin and pages with \
                       `cursor`. `vector` ranks nearest neighbours over persisted embeddings; `mixed` runs keyword and \
                       vector side by side and fuses them into one ranked page, each hit's `reasons` saying which half \
                       found it (`via` keyword or vector). Both need `k`, the number of hits; the older \
                       `\"mode\": {\"k\": n}` still means vector. Vector search is exact unless the operator declared the \
                       approximate index; then output `approximate` is true, and the hits may miss true neighbours and \
                       are never complete. When the meaning search cannot run, vector and mixed answer with keyword hits \
                       for the same text, with no cursor, and set output `limited`: its `kind` is `model-unreachable`, \
                       `declaration-broken` or `no-vectors` (the store holds no embeddings; `not_embedded_yet` then \
                       counts the nodes), beside the cause in words. Vector and mixed fail loud on an artifact ingested \
                       structural-only (no embeddings, no summaries). They also refuse, rather than discard, every \
                       request input an unpaged HEAD-only top-k cannot carry: `fields`, `imports`, `language`, `kind`, \
                       `version_range`, `cursor`, and a `version_pin` behind HEAD."
    )]
    async fn hylla_search_tool(
        &self,
        Parameters(params): Parameters<SearchParams>,
    ) -> Result<Json<SearchOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_search")?;
        self.run_search(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl hylla_search::QueryEmbedder for HyllaServer {
    async fn embed_query(&self, text: &str) -> Result<Vec<f32>, hylla_search::EmbedFailure> {
        hylla_search::ModelRoute::new(
            self.content_embedding()
                .await
                .map(|runtime| {
                    move |text: String| -> hylla_search::ModelCall<'_, hylla_llm::LlmError> {
                        let embedder = runtime.embedder();
                        Box::pin(async move { embedder.embed(&[text.as_str()]).await })
                    }
                })
                .map_err(|unavailable| {
                    format!("this server cannot embed: {}", unavailable.0.explain())
                }),
        )
        .embed_query(text)
        .await
    }
}

impl HyllaServer {
    async fn run_search(&self, params: SearchParams) -> Result<SearchOutput, ToolError> {
        let plan = plan(params.mode.as_ref(), params.k)?;
        // FIRST, ahead of authority resolution and of the query embed: both cost
        // the caller real work, and a refusal charged for is a refund, not a
        // refusal.
        if plan != hylla_search::SearchPlan::Keyword
            && let Some(refusal) = refused_vector_filter(&params)
        {
            return Err(ToolError::VectorModeUnsupported { refusal });
        }
        // Authority mandatory: the read is pinned to ONE artifact+branch at a
        // concrete snapshot BEFORE any storage touch — `bounded.at` (the
        // resolved pin) flows into `SearchQuery.snapshot`, and the bound
        // artifact scope replaces the retired partial-pair widening.
        let artifact_id = params.artifact_id.clone();
        let branch = params.branch.clone();
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        // The resolved pin is ALWAYS a concrete `At(snapshot)` (authority_gate
        // guarantees it) — the recency origin the activation decay measures
        // from AND the snapshot the reinforce is stamped at.
        let now = match bounded.at {
            hylla_model::SnapshotPredicate::At(snap) => snap,
            other => unreachable!("resolve_bounded_read always yields At(_): {other:?}"),
        };
        let artifact_scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());
        let scope_binding = self.scope();
        // Weighted rank: every leg folds the durable veracity and the
        // non-versioned activation axes into the ranking with the server's
        // resolved weights.
        let weights = self.blend_weights();
        let (hits, truncated, next_cursor, approximate, limited) = match plan {
            hylla_search::SearchPlan::Meaning(k) | hylla_search::SearchPlan::Mixed(k) => {
                if !self
                    .check_vector_head(artifact_id, branch, &bounded)
                    .await?
                {
                    return Err(ToolError::VectorModeUnsupported {
                        refusal: VectorRefusal::VersionPin,
                    });
                }
                // Before the query embed, which the caller pays for.
                self.refuse_structural_only(&bounded.artifact_ref).await?;
                let vector_mode = self.vector_search();
                let query = hylla_model::SearchQuery {
                    query: params.query,
                    scope: Some(artifact_scope.clone()),
                    snapshot: Some(bounded.at),
                    ..Default::default()
                };
                if let hylla_search::SearchPlan::Mixed(k) = plan {
                    let answer = hylla_search::mixed_page(
                        self.storage(),
                        self,
                        hylla_search::MixedRequest {
                            scope: artifact_scope,
                            query,
                            k,
                            mode: vector_mode,
                            now,
                        },
                        &weights,
                        |hit| visible(scope_binding, hit.kind.as_str(), hit.language.as_deref()),
                    )
                    .await?;
                    (
                        answer.page.items,
                        answer.page.truncated,
                        answer.page.next_cursor,
                        answer.approximate,
                        answer.limited,
                    )
                } else {
                    let answer = hylla_search::meaning_search(
                        self.storage(),
                        self,
                        query,
                        k,
                        vector_mode,
                        &weights,
                        now,
                    )
                    .await?;
                    // The declared mode decides the statement, not the hits: an
                    // approximate search returning zero rows is still
                    // approximate. Keyword hits served in its place never are.
                    // `truncated` is the leg's own: it retrieves past `k` so
                    // the exploration stage has candidates, and says when it cut.
                    let approximate = answer.limited.is_none() && vector_mode.is_approximate();
                    (
                        answer.page.items.into_iter().map(Into::into).collect(),
                        answer.page.truncated,
                        answer.page.next_cursor,
                        approximate,
                        answer.limited,
                    )
                }
            }
            hylla_search::SearchPlan::Keyword => {
                // Storage offsets only have meaning in the ranking that produced them.
                let prefix = format!("keyword:{}:", now.value());
                let after = params.cursor.as_deref().map(|token| {
                    token.strip_prefix(&prefix).map(hylla_model::Cursor::new).ok_or(
                        ToolError::SearchInvalid {
                            reason: "cursor does not match this snapshot; restart the search without a cursor",
                        },
                    )
                }).transpose()?;
                let query = hylla_model::SearchQuery {
                    query: params.query,
                    fields: params.fields.into_iter().map(Into::into).collect(),
                    imports: params.imports.map(Into::into),
                    language: params.language.map(Into::into),
                    kind: params.kind.map(Into::into),
                    scope: Some(artifact_scope),
                    snapshot: Some(bounded.at),
                    after,
                    page_rows: None,
                };
                let page =
                    hylla_search::search_weighted(self.storage(), query, &weights, now).await?;
                (
                    page.items.into_iter().map(Into::into).collect(),
                    page.truncated,
                    page.next_cursor
                        .map(|cursor| hylla_model::Cursor::new(format!("{prefix}{cursor}"))),
                    false,
                    None,
                )
            }
        };

        if plan != hylla_search::SearchPlan::Keyword {
            self.ensure_same_publication(&bounded).await?;
        }

        // Scope-filter to the hits the caller may actually see, THEN reinforce
        // (OQ8): usage = what the agent was really served, so a scope-elided or
        // budget-elided hit is never counted — keeps the ranking self-reinforce
        // honest for the audit tier.
        let served: Vec<hylla_search::RankedHit> = hits
            .into_iter()
            .filter(|ranked: &hylla_search::RankedHit| {
                visible(
                    scope_binding,
                    ranked.hit.kind.as_str(),
                    ranked.hit.language.as_deref(),
                )
            })
            .collect();
        // Reinforce each served node EXACTLY ONCE. A single node can surface
        // multiple times in `served` — the imports facet emits one hit per
        // matching `imports` edge (imports.rs), so a node importing a package
        // via two edges appears twice — but usage = "the agent was served this
        // node", a per-node retrieval fact, not a per-edge one. `record_activation`
        // increments once per slice element (activation.rs has no internal
        // de-dup — "each execute is its own increment"), so a duplicated id
        // would double-count. De-dup HERE, order-preserving (first occurrence
        // kept) so the reinforce set mirrors ranked order.
        let mut seen = std::collections::HashSet::new();
        let served_ids: Vec<hylla_model::NodeId> = served
            .iter()
            .filter(|ranked| seen.insert(ranked.hit.id.clone()))
            .map(|ranked| ranked.hit.id.clone())
            .collect();
        if params.reinforce && !scope_binding.published_graph && !served_ids.is_empty() {
            // Reinforce the SERVED ids only — the sole activation-write surface
            // (plain `hylla_search::search`/`Storage::search` never records).
            self.storage().record_activation(&served_ids, now).await?;
        }

        let items = served
            .into_iter()
            .map(|ranked| SearchHitDto {
                id: ranked.hit.id.to_string(),
                kind: ranked.hit.kind.to_string(),
                name: ranked.hit.name.to_string(),
                language: ranked.hit.language.map(|l| l.to_string()),
                score: ranked.hit.score,
                explored: ranked.hit.explored,
                reasons: ranked
                    .reasons
                    .into_iter()
                    .map(|reason| MatchReasonDto {
                        via: match reason.via {
                            hylla_search::MatchVia::Keyword => "keyword",
                            hylla_search::MatchVia::Vector => "vector",
                        }
                        .to_owned(),
                        score: reason.score,
                    })
                    .collect(),
            })
            .collect();

        Ok(SearchOutput {
            read_at: now.value(),
            items,
            truncated,
            next_cursor: next_cursor.map(|c| c.to_string()),
            approximate,
            limited: limited.map(LimitedDto::from),
        })
    }
}

#[cfg(test)]
mod tests {
    mod publication;

    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, HashHex, Node, NodeCore,
        NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    };
    use hylla_storage::{WorkingAdvance, WorkingSetOp};
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::make_located_node;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;
    use crate::authority::{AuthorityBinding, VersionPin};

    /// xxHash64-shaped `region_hash` a first-edit working advance anchors on.
    const REGION_HEX: &str = "ef46db3751d8e999";

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-search-fixture", "main").unwrap()
    }

    /// Convenience: full authority params pinned to `pin` (default `@LATEST`).
    fn params_at(query: &str, artifact: &ArtifactRef, pin: &str) -> SearchParams {
        SearchParams {
            query: query.into(),
            fields: Vec::new(),
            imports: None,
            language: None,
            kind: None,
            reinforce: true,
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some(pin.into()),
            version_range: None,
            cursor: None,
            mode: None,
            k: None,
        }
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, name: &str) -> Node {
        node_at(
            artifact,
            segment,
            kind,
            name,
            Snapshot::committed(1).unwrap(),
        )
    }

    fn node_at(
        artifact: &ArtifactRef,
        segment: &str,
        kind: &str,
        name: &str,
        snap: Snapshot,
    ) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(snap),
            enrichment: None,
        }
    }

    async fn server_with(nodes: Vec<Node>, scope: ScopeBinding) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_search_schema()
            .await
            .expect("ensure_search_schema");
        if !nodes.is_empty() {
            let artifact_scope = nodes[0].core.scope.clone();
            storage
                .apply(ChangeSet {
                    scope: artifact_scope,
                    evict_file_paths: Vec::new(),
                    nodes,
                    edges: Vec::new(),
                })
                .await
                .expect("apply");
        }
        HyllaServer::new(scope, Arc::new(storage))
    }

    /// Applies each node in its OWN changeset (forward-only per artifact+branch)
    /// so a fixture can span multiple committed bands and branches — the
    /// single-changeset `server_with` cannot mint band N then band N+1.
    async fn server_with_bands(nodes: Vec<Node>, scope: ScopeBinding) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_search_schema()
            .await
            .expect("ensure_search_schema");
        for n in nodes {
            let node_scope = n.core.scope.clone();
            storage
                .apply(ChangeSet {
                    scope: node_scope,
                    evict_file_paths: Vec::new(),
                    nodes: vec![n],
                    edges: Vec::new(),
                })
                .await
                .expect("apply");
        }
        HyllaServer::new(scope, Arc::new(storage))
    }

    #[tokio::test]
    async fn hylla_search_returns_a_typed_scope_visible_hit() {
        let artifact = artifact();
        let target = node(
            &artifact,
            "target.rs",
            "code.Function",
            "distinctivesearchtool",
        );
        let server = server_with(vec![target.clone()], ScopeBinding::unrestricted()).await;

        let out = server
            .run_search(params_at("distinctivesearchtool", &artifact, "@LATEST"))
            .await
            .expect("search");

        assert_eq!(out.items.len(), 1);
        assert_eq!(out.items[0].id, target.core.id.to_string());
        assert_eq!(out.items[0].kind, "code.Function");
        assert!(!out.truncated);
    }

    #[tokio::test]
    async fn hylla_search_drops_hits_outside_the_scope_bindings_kind_allow_list() {
        let artifact = artifact();
        let target = node(&artifact, "target.rs", "code.Class", "scopefilteredhit");
        let mut scope = ScopeBinding::unrestricted();
        scope.kinds_allow = Some(std::collections::HashSet::from([String::from(
            "code.Function",
        )]));
        let server = server_with(vec![target], scope).await;

        let out = server
            .run_search(params_at("scopefilteredhit", &artifact, "@LATEST"))
            .await
            .expect("search");

        assert!(
            out.items.is_empty(),
            "a code.Class hit must be dropped under a code.Function-only allow list"
        );
    }

    #[tokio::test]
    async fn hylla_search_cursor_resumes_a_truncated_page_with_no_overlap() {
        let artifact = artifact();
        let total = 25;
        let mut nodes = Vec::with_capacity(total);
        for i in 0..total {
            let mut n = node(&artifact, &format!("mcpcursor{i}.rs"), "code.Function", "x");
            n.core.name = "mcpcursortargetterm".into();
            nodes.push(n);
        }
        let server = server_with(nodes, ScopeBinding::unrestricted()).await;

        let page1 = server
            .run_search(params_at("mcpcursortargetterm", &artifact, "@LATEST"))
            .await
            .expect("page 1 search");
        assert!(page1.truncated);
        let cursor = page1
            .next_cursor
            .clone()
            .expect("truncated page has a cursor");

        let page2 = server
            .run_search(SearchParams {
                cursor: Some(cursor.clone()),
                ..params_at("mcpcursortargetterm", &artifact, "@LATEST")
            })
            .await
            .expect("page 2 search");
        assert!(!page2.truncated);
        assert_eq!(page2.items.len(), 5);

        let page1_ids: std::collections::HashSet<_> =
            page1.items.iter().map(|h| h.id.clone()).collect();
        assert!(
            page2.items.iter().all(|h| !page1_ids.contains(&h.id)),
            "page 2 must be byte-distinct from page 1, not a re-fetch of the same first page"
        );

        server
            .storage()
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![node_at(
                    &artifact,
                    "added.rs",
                    "code.Function",
                    "mcpcursortargetterm",
                    Snapshot::committed(2).unwrap(),
                )],
                edges: Vec::new(),
            })
            .await
            .unwrap();
        let error = server
            .run_search(SearchParams {
                cursor: Some(cursor),
                ..params_at("mcpcursortargetterm", &artifact, "@LATEST")
            })
            .await
            .expect_err("a page from another snapshot must not resume this ranking");
        assert!(error.to_string().contains("snapshot"), "{error}");
        assert!(error.to_string().contains("restart"), "{error}");
    }

    /// The bake-off bug this unit fixes, exercised through the wire tool: a
    /// `kind` param must strictly exclude a mismatched kind, not merely
    /// reorder it.
    #[tokio::test]
    async fn hylla_search_kind_param_returns_only_the_requested_kind() {
        let artifact = artifact();
        let struct_node = node(&artifact, "struct.rs", "code.struct_item", "mcpkindprobe");
        let fn_node = node(&artifact, "fn.rs", "code.function_item", "mcpkindprobe");
        let server = server_with(
            vec![struct_node.clone(), fn_node],
            ScopeBinding::unrestricted(),
        )
        .await;

        let out = server
            .run_search(SearchParams {
                kind: Some("code.struct_item".into()),
                ..params_at("mcpkindprobe", &artifact, "@LATEST")
            })
            .await
            .expect("kind-filtered search");

        assert_eq!(out.items.len(), 1);
        assert_eq!(out.items[0].id, struct_node.core.id.to_string());
        assert_eq!(out.items[0].kind, "code.struct_item");
    }

    #[tokio::test]
    async fn hylla_search_tool_rejects_an_unknown_wire_param_instead_of_silently_ignoring_it() {
        let err = serde_json::from_value::<SearchParams>(serde_json::json!({
            "query": "anything",
            "artifact_id": "github.com/me/foo",
            "branch": "main",
            "version_pin": "@LATEST",
            "not_a_real_param": "xyz",
        }))
        .expect_err("an unknown field must fail deserialization, not be silently dropped");
        assert!(err.to_string().contains("not_a_real_param"));
    }

    fn keyword_body() -> serde_json::Value {
        serde_json::json!({
            "query": "anything",
            "artifact_id": "github.com/me/foo",
            "branch": "main",
            "version_pin": "@LATEST",
        })
    }

    #[test]
    fn hylla_search_wire_body_without_mode_still_deserializes() {
        let params = serde_json::from_value::<SearchParams>(keyword_body())
            .expect("a pre-existing keyword body must survive the added mode field");
        assert!(
            params.mode.is_none(),
            "an omitted mode must stay absent, never a silently-chosen retrieval mode"
        );
    }

    #[test]
    fn hylla_search_mode_object_without_k_fails_deserialization() {
        let mut body = keyword_body();
        body["mode"] = serde_json::json!({});
        let err = serde_json::from_value::<SearchParams>(body)
            .expect_err("k is required: a defaulted neighbour count is a silent cap");
        assert!(err.to_string().contains("missing field `k`"), "{err}");
    }

    /// `k` beside a keyword search is refused, never ignored: keyword search
    /// pages instead.
    #[test]
    fn hylla_search_top_level_k_without_a_vector_or_mixed_mode_is_refused() {
        let mut body = keyword_body();
        body["k"] = serde_json::json!(8);
        let params = serde_json::from_value::<SearchParams>(body).expect("k is a wire key");
        let err = plan(params.mode.as_ref(), params.k)
            .expect_err("a top-level k must be loud, not ignored");
        assert!(matches!(err, ToolError::SearchInvalid { .. }), "{err:?}");
        assert!(err.to_string().contains("pages instead"), "{err}");
    }

    #[test]
    fn hylla_search_unknown_key_inside_mode_fails_deserialization() {
        let mut body = keyword_body();
        body["mode"] = serde_json::json!({ "k": 8, "kk": 9 });
        let err = serde_json::from_value::<SearchParams>(body)
            .expect_err("a misspelled inner key must fail, not be dropped");
        assert!(err.to_string().contains("unknown field `kk`"), "{err}");
    }

    /// The schema is what an MCP client actually reads, so the wire contract is
    /// asserted on generated output rather than inferred from the derive.
    #[test]
    fn hylla_search_schema_exposes_mode_as_optional_with_a_required_k() {
        let schema =
            serde_json::to_value(schemars::schema_for!(SearchParams)).expect("schema JSON");
        assert!(
            schema["properties"]["mode"].is_object(),
            "mode must be a visible property: {schema}"
        );
        let required = schema["required"].as_array().expect("required fields");
        assert!(
            !required.iter().any(|f| f.as_str() == Some("mode")),
            "mode must stay optional: {schema}"
        );
        let inner = schema["$defs"]["VectorMode"]["required"]
            .as_array()
            .unwrap_or_else(|| panic!("VectorMode required list: {schema}"));
        assert!(
            inner.iter().any(|f| f.as_str() == Some("k")),
            "k must be schema-required: {schema}"
        );
    }

    /// One variant per refused input, no catch-all and no shared param: the
    /// param is the machine-readable tag a wire caller branches on, so two
    /// variants reporting the same one would collapse the branch.
    #[test]
    fn vector_refusal_names_every_refused_input_exactly_once() {
        let params: Vec<&str> = VectorRefusal::ALL.iter().map(|r| r.param()).collect();
        let mut sorted = params.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(
            sorted,
            [
                "cursor",
                "fields",
                "imports",
                "kind",
                "language",
                "version_pin",
                "version_range"
            ],
            "{params:?}"
        );
    }

    /// The param names are asserted against the schema an MCP client actually
    /// reads, so renaming a wire field cannot leave a refusal pointing at a
    /// param that no longer exists.
    #[test]
    fn vector_refusal_params_are_real_search_params_properties() {
        let schema =
            serde_json::to_value(schemars::schema_for!(SearchParams)).expect("schema JSON");
        for refusal in VectorRefusal::ALL {
            assert!(
                schema["properties"][refusal.param()].is_object(),
                "`{}` is not a wire property: {schema}",
                refusal.param()
            );
        }
    }

    /// The description mapping is total and distinct — a shared or empty reason
    /// is the staleness the single macro invocation exists to prevent.
    #[test]
    fn vector_refusal_descriptions_are_present_and_distinct() {
        let mut whys: Vec<&str> = VectorRefusal::ALL.iter().map(|r| r.why()).collect();
        assert!(whys.iter().all(|w| !w.trim().is_empty()), "{whys:?}");
        let total = whys.len();
        whys.sort_unstable();
        whys.dedup();
        assert_eq!(whys.len(), total, "duplicated reason: {whys:?}");
    }

    /// Model identity for the refusal observers' embedder.
    const OBSERVER_MODEL: &str = "hylla-mcp-vector-refusal-observer";

    /// A server under two observers, two subsystems. The embedder is Hylla's
    /// own client against a loopback model counting every request, so an
    /// embedding call is read where the spend would land; `schema` false leaves
    /// the corpus with no tables, so ANY storage read fails loud instead of
    /// being unobservable. Both halves are armed by the control tests below.
    struct Observed {
        server: HyllaServer,
        embeds: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Observed {
        fn embeds(&self) -> usize {
            self.embeds.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    async fn observed_server(schema: bool) -> Observed {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        if schema {
            // A store that backs vectors, so a vector call reaches the model.
            storage
                .configure_embedding_dim(crate::testing::dimension())
                .expect("vector width");
            storage.ensure_schema().await.expect("ensure_schema");
            storage
                .ensure_search_schema()
                .await
                .expect("ensure_search_schema");
            let artifact = artifact();
            storage
                .apply(ChangeSet {
                    scope: Scope::Artifact(artifact.clone()),
                    evict_file_paths: Vec::new(),
                    nodes: vec![node(&artifact, "obs.rs", "code.Function", "observerprobe")],
                    edges: Vec::new(),
                })
                .await
                .expect("apply");
        }
        let (runtime, embeds) =
            crate::testing::loopback_runtime(OBSERVER_MODEL, crate::testing::dimension());
        let server = HyllaServer::with_gdd_wal(
            ScopeBinding::unrestricted(),
            Arc::new(storage),
            std::env::temp_dir().join(format!("hylla-vector-refusal-wal-{}", uuid::Uuid::new_v4())),
            Ok(runtime),
        );
        Observed { server, embeds }
    }

    /// Vector-mode params carrying exactly one refused input, applied by
    /// `mutate` so each caller names its own wire param. The corpus has no
    /// schema, so any refusal that did NOT fire ahead of storage fails loud.
    async fn vector_refusal_error(mutate: impl FnOnce(&mut SearchParams)) -> ToolError {
        let mut params = SearchParams {
            mode: Some(SearchMode::Vector(VectorMode { k: 4 })),
            ..params_at("refusalprobe", &artifact(), "@LATEST")
        };
        mutate(&mut params);
        let observed = observed_server(false).await;
        let err = observed
            .server
            .run_search(params)
            .await
            .expect_err("a discarded predicate must be refused, never dropped");
        assert_eq!(
            observed.embeds(),
            0,
            "refusal must fire before any embedding call: {err:?}"
        );
        err
    }

    /// A vector-mode call pinned BEHIND head over a two-band corpus — the one
    /// refusal no request alone decides, so it cannot share the params-only
    /// driver above.
    async fn historical_pin_error() -> ToolError {
        let artifact = artifact();
        let old = node_at(
            &artifact,
            "old.rs",
            "code.Function",
            "histprobe",
            Snapshot::committed(1).unwrap(),
        );
        let new = node_at(
            &artifact,
            "new.rs",
            "code.Function",
            "histprobe",
            Snapshot::committed(2).unwrap(),
        );
        server_with_bands(vec![old, new], ScopeBinding::unrestricted())
            .await
            .run_search(SearchParams {
                mode: Some(SearchMode::Vector(VectorMode { k: 4 })),
                ..params_at("histprobe", &artifact, "snapshot:1000000")
            })
            .await
            .expect_err("a pin older than HEAD must never be answered from HEAD")
    }

    /// Drives `run_search` into `refusal`. Exhaustive on the inventory: a
    /// variant added without a request that raises it fails to COMPILE, so
    /// `ALL` cannot grow a member no return site can produce.
    async fn raise_refusal(refusal: VectorRefusal) -> ToolError {
        match refusal {
            VectorRefusal::Fields => vector_refusal_error(|p| p.fields = vec!["name".into()]).await,
            VectorRefusal::Imports => {
                vector_refusal_error(|p| p.imports = Some("serde".into())).await
            }
            VectorRefusal::Language => {
                vector_refusal_error(|p| p.language = Some("rust".into())).await
            }
            VectorRefusal::Kind => {
                vector_refusal_error(|p| p.kind = Some("code.Function".into())).await
            }
            VectorRefusal::VersionRange => {
                vector_refusal_error(|p| {
                    p.version_range = Some("snapshot:1000000..snapshot:1000000".into());
                })
                .await
            }
            VectorRefusal::Cursor => {
                vector_refusal_error(|p| p.cursor = Some("opaque".into())).await
            }
            VectorRefusal::VersionPin => historical_pin_error().await,
        }
    }

    /// THE ORACLE: every inventoried refusal reaches the caller as its OWN
    /// matchable variant. Ranges over `ALL` rather than the conditions someone
    /// remembered, and compares VARIANTS — a rendered-string check would pass
    /// for any refusal whose message merely contains the needle.
    #[tokio::test]
    async fn every_inventoried_refusal_reaches_the_caller_as_its_own_variant() {
        for expected in VectorRefusal::ALL {
            match raise_refusal(*expected).await {
                ToolError::VectorModeUnsupported { refusal } => assert_eq!(
                    refusal, *expected,
                    "{expected:?} raised the wrong variant: {refusal:?}"
                ),
                other => panic!("expected a typed vector refusal for {expected:?}, got {other:?}"),
            }
        }
    }

    /// The variant must survive the JSON boundary an MCP client actually reads:
    /// a tagged `hylla_error` plus the refused param, so the client branches on
    /// a field instead of parsing the sentence. Distinctness is asserted here
    /// too — a shared tag collapses the branch the variants exist to give.
    #[test]
    fn every_refusal_reaches_the_wire_as_a_distinct_tagged_param() {
        let mut tags: Vec<String> = Vec::new();
        for refusal in VectorRefusal::ALL {
            let wire: rmcp::ErrorData =
                ToolError::VectorModeUnsupported { refusal: *refusal }.into();
            let payload = wire.data.expect("a vector refusal carries branch data");
            assert_eq!(
                payload["hylla_error"], "vector-mode-unsupported",
                "{payload}"
            );
            assert_eq!(payload["refused_param"], refusal.param(), "{payload}");
            tags.push(payload["refused_param"].to_string());
        }
        let total = tags.len();
        tags.sort();
        tags.dedup();
        assert_eq!(
            tags.len(),
            total,
            "two refusals share one wire tag: {tags:?}"
        );
    }

    /// Arms the STORAGE observer: with no refused input the identical call
    /// reaches the schema-less corpus and fails there. Without this the ranged
    /// oracle above could pass over a storage nothing ever touched.
    #[tokio::test]
    async fn vector_refusal_storage_observer_is_armed() {
        let err = observed_server(false)
            .await
            .server
            .run_search(SearchParams {
                mode: Some(SearchMode::Vector(VectorMode { k: 4 })),
                ..params_at("refusalprobe", &artifact(), "@LATEST")
            })
            .await
            .expect_err("an unfiltered vector call must reach the unusable storage");
        assert!(
            !matches!(err, ToolError::VectorModeUnsupported { .. }),
            "the storage read never happened, so the observer proves nothing: {err:?}"
        );
    }

    /// Arms the EMBEDDER observer: with a usable corpus and no refused
    /// predicate, the same call does reach the model.
    #[tokio::test]
    async fn vector_refusal_embedder_observer_is_armed() {
        let observed = observed_server(true).await;
        let answered = observed
            .server
            .run_search(SearchParams {
                mode: Some(SearchMode::Vector(VectorMode { k: 4 })),
                ..params_at("observerprobe", &artifact(), "@LATEST")
            })
            .await;
        assert!(
            observed.embeds() > 0,
            "an unrefused vector call never reached the model, so the observer proves nothing (answered: {})",
            answered.is_ok()
        );
    }

    /// An agent reads the description INSTEAD of this source, so it is locked
    /// to the contract it advertises rather than to itself: every retrieval
    /// knob it names must be a real schema property, and the registry summary
    /// (which feeds the generated docs and the seeded agent-protocol skill)
    /// must agree with it on what selects vector.
    #[test]
    fn hylla_search_description_is_locked_to_the_wire_contract() {
        let routed = HyllaServer::search_tool_router().list_all();
        let description = routed
            .iter()
            .find(|t| t.name == "hylla_search")
            .and_then(|t| t.description.clone())
            .expect("hylla_search is routed and described");
        let schema =
            serde_json::to_value(schemars::schema_for!(SearchParams)).expect("schema JSON");
        for knob in ["mode", "version_range", "cursor"] {
            assert!(
                description.contains(knob) && schema["properties"][knob].is_object(),
                "description names `{knob}` but the wire schema does not expose it: {description}"
            );
        }
        let summary = crate::registry::find("hylla_search")
            .expect("hylla_search is registered")
            .summary;
        assert!(
            summary.contains("mode") && description.contains("mode"),
            "summary and description must agree `mode` selects vector: {summary}"
        );
    }

    /// The description an MCP client is actually served, read back off the
    /// router rather than off the source string.
    fn routed_search_description() -> String {
        HyllaServer::search_tool_router()
            .list_all()
            .iter()
            .find(|t| t.name == "hylla_search")
            .and_then(|t| t.description.clone())
            .expect("hylla_search is routed and described")
            .to_string()
    }

    /// Asserts the served description names `refusal`'s param — what a caller
    /// can observe before spending a call on an input that is refused. The
    /// per-variant REASON is not asserted here: it reaches the caller through
    /// the typed error, and duplicating every sentence into the string every
    /// agent loads would buy staleness, not clarity.
    fn assert_description_names(refusal: VectorRefusal) {
        let description = routed_search_description();
        assert!(
            description.contains(refusal.param()),
            "`{}` is refused but unadvertised: {description}",
            refusal.param()
        );
    }

    /// `#[tool(description = ...)]` takes a literal (rmcp-macros parses it as a
    /// `String`), so the advertised set cannot be rendered from the inventory —
    /// this is what makes a variant added without a description fail instead.
    #[test]
    fn description_advertises_every_inventoried_refusal() {
        for refusal in VectorRefusal::ALL {
            assert_description_names(*refusal);
        }
    }

    /// The description names every kind of limited answer, a vector-less
    /// store among them, so an agent predicts each from the text alone.
    #[test]
    fn description_names_every_kind_of_limited_answer() {
        let description = routed_search_description();
        for kind in [
            hylla_search::LimitedKind::ModelUnreachable,
            hylla_search::LimitedKind::DeclarationBroken,
            hylla_search::LimitedKind::NoVectors,
        ] {
            assert!(
                description.contains(kind.as_str()),
                "{kind:?}: {description}"
            );
        }
        assert!(description.contains("no embeddings"), "{description}");
    }

    /// On the wire, `mode` and `k` name one plan together, or the call is
    /// refused naming what to change.
    #[test]
    fn the_wire_mode_and_k_name_one_plan() {
        use hylla_search::SearchPlan as Plan;
        let one = std::num::NonZeroU32::new(5).unwrap();
        type Case = (&'static str, serde_json::Value, Result<Plan, &'static str>);
        let cases: [Case; 10] = [
            ("no mode", serde_json::json!({}), Ok(Plan::Keyword)),
            (
                "keyword by name",
                serde_json::json!({"mode": "keyword"}),
                Ok(Plan::Keyword),
            ),
            (
                "vector by name",
                serde_json::json!({"mode": "vector", "k": 5}),
                Ok(Plan::Meaning(one)),
            ),
            (
                "the older vector spelling",
                serde_json::json!({"mode": {"k": 5}}),
                Ok(Plan::Meaning(one)),
            ),
            (
                "mixed",
                serde_json::json!({"mode": "mixed", "k": 5}),
                Ok(Plan::Mixed(one)),
            ),
            (
                "mixed without k",
                serde_json::json!({"mode": "mixed"}),
                Err("needs `k`"),
            ),
            (
                "keyword with k",
                serde_json::json!({"k": 5}),
                Err("pages instead"),
            ),
            (
                "k twice",
                serde_json::json!({"mode": {"k": 5}, "k": 5}),
                Err("give `k` once"),
            ),
            (
                "k zero",
                serde_json::json!({"mode": "mixed", "k": 0}),
                Err("greater than zero"),
            ),
            (
                "an unknown name",
                serde_json::json!({"mode": "semantic"}),
                Err("unknown variant"),
            ),
        ];
        for (case, extra, expected) in cases {
            let mut wire = serde_json::json!({"query": "q", "artifact_id": "a", "branch": "main"});
            for (key, value) in extra.as_object().expect("an object") {
                wire[key] = value.clone();
            }
            let plan = serde_json::from_value::<SearchParams>(wire)
                .map_err(|err| err.to_string())
                .and_then(|params| {
                    plan(params.mode.as_ref(), params.k).map_err(|err| err.to_string())
                });
            match (plan, expected) {
                (Ok(got), Ok(want)) => assert_eq!(got, want, "{case}"),
                (Err(got), Err(want)) => assert!(got.contains(want), "{case}: {got}"),
                (got, want) => panic!("{case}: got {got:?}, want {want:?}"),
            }
        }
    }

    /// `mode` selects the vector path. A corpus that backs no vector index is
    /// found before any embed: the answer is the keyword hits, marked limited
    /// with kind `no-vectors` and a count of the nodes, never an empty page.
    #[tokio::test]
    async fn hylla_search_on_a_vector_less_corpus_answers_keyword_hits_marked_no_vectors() {
        let artifact = artifact();
        let target = node(&artifact, "modeprobe.rs", "code.Function", "modeprobeterm");
        // `server_with` never configures an embedding width, so this corpus backs
        // no vector index.
        let server = server_with(vec![target], ScopeBinding::unrestricted()).await;

        let keyword = server
            .run_search(params_at("modeprobeterm", &artifact, "@LATEST"))
            .await
            .expect("keyword search still serves this corpus");
        assert_eq!(keyword.items.len(), 1);

        for (case, mode, k) in [
            ("vector", SearchMode::Vector(VectorMode { k: 8 }), None),
            ("mixed", SearchMode::Named(SearchModeName::Mixed), Some(8)),
        ] {
            let answer = server
                .run_search(SearchParams {
                    mode: Some(mode),
                    k,
                    ..params_at("modeprobeterm", &artifact, "@LATEST")
                })
                .await
                .unwrap_or_else(|err| panic!("{case}: never refused: {err:?}"));
            let names: Vec<&str> = answer.items.iter().map(|hit| hit.name.as_str()).collect();
            assert_eq!(names, vec!["modeprobeterm"], "{case}");
            let limited = answer.limited.as_ref().expect("limited");
            assert_eq!(limited.kind, "no-vectors", "{case}");
            assert_eq!(limited.not_embedded_yet, Some(1), "{case}");
            assert_eq!(answer.next_cursor, None, "{case}");
        }
    }

    /// A query that cannot be embedded, because the model server is down or
    /// because no embedding declaration resolved: vector mode answers with the
    /// keyword hits for the same text, and the mark naming the failure reaches
    /// the caller, on the wire too. Keyword mode carries no mark.
    #[tokio::test]
    async fn a_vector_search_that_cannot_embed_answers_keyword_hits_marked_limited() {
        const ABSENT_KEY: &str = "HYLLA_MCP_TEST_ABSENT_SEARCH_KEY";
        type Runtime = Result<
            hylla_ingest::embedding::ContentEmbeddingRuntime,
            hylla_ingest::ContentRuntimeError,
        >;
        let model_down: fn() -> Runtime = || Ok(crate::testing::unreachable_runtime());
        let undeclared: fn() -> Runtime = || {
            Err(hylla_ingest::ContentRuntimeError::ApiKeyEnvVarUnset {
                algo: hylla_ingest::EMBED_CONTENT_ALGO.to_owned(),
                var: ABSENT_KEY.to_owned(),
                looked_in: hylla_config::login_shell::LOOKED_IN_THIS_PROCESS,
            })
        };
        // (case, the server's embedding route, the kind, a word the cause must hold)
        let cases = [
            (
                "the model server is down",
                model_down,
                "model-unreachable",
                "",
            ),
            (
                "no declaration resolved",
                undeclared,
                "declaration-broken",
                ABSENT_KEY,
            ),
        ];
        for (case, runtime, kind, needle) in cases {
            let artifact = artifact();
            let target = node(
                &artifact,
                "limitprobe.rs",
                "code.Function",
                "limitprobeterm",
            );
            let storage = SqliteStorage::open_in_memory().await.expect("open");
            // A store that backs vectors, so the embed is what fails.
            storage
                .configure_embedding_dim(crate::testing::dimension())
                .expect("vector width");
            storage.ensure_schema().await.expect("ensure_schema");
            storage
                .ensure_search_schema()
                .await
                .expect("ensure_search_schema");
            storage
                .apply(ChangeSet {
                    scope: Scope::Artifact(artifact.clone()),
                    evict_file_paths: Vec::new(),
                    nodes: vec![target],
                    edges: Vec::new(),
                })
                .await
                .expect("apply");
            let server = HyllaServer::with_ephemeral_gdd_wal(
                ScopeBinding::unrestricted(),
                Arc::new(storage),
                runtime(),
            );

            for (mode, k) in [
                (SearchMode::Vector(VectorMode { k: 4 }), None),
                (SearchMode::Named(SearchModeName::Mixed), Some(4)),
            ] {
                let case = format!("{case}, {mode:?}");
                let answer = server
                    .run_search(SearchParams {
                        mode: Some(mode),
                        k,
                        ..params_at("limitprobeterm", &artifact, "@LATEST")
                    })
                    .await
                    .unwrap_or_else(|err| panic!("{case}: never refused: {err:?}"));
                let names: Vec<&str> = answer.items.iter().map(|hit| hit.name.as_str()).collect();
                assert_eq!(names, vec!["limitprobeterm"], "{case}: the keyword hits");
                assert!(
                    !answer.approximate,
                    "{case}: keyword hits are never approximate"
                );
                let wire = serde_json::to_value(&answer).expect("json");
                assert_eq!(
                    wire["limited"]["reason"], "meaning-search-failed",
                    "{case}: {wire}"
                );
                assert_eq!(wire["limited"]["kind"], kind, "{case}: {wire}");
                assert!(
                    wire["limited"].get("not_embedded_yet").is_none(),
                    "{case}: no cheap count for a store with vectors: {wire}"
                );
                let cause = wire["limited"]["cause"].as_str().expect("a named cause");
                assert!(
                    !cause.is_empty() && cause.contains(needle),
                    "{case}: {wire}"
                );
                let message = wire["limited"]["message"].as_str().expect("a sentence");
                assert!(
                    message.contains(cause) && message.contains("keyword hits"),
                    "{case}: {message}"
                );
            }

            let keyword = server
                .run_search(params_at("limitprobeterm", &artifact, "@LATEST"))
                .await
                .expect("keyword search");
            let wire = serde_json::to_value(&keyword).expect("json");
            assert!(
                wire.get("limited").is_none(),
                "{case}: keyword mode is not limited: {wire}"
            );
        }
    }

    /// A corpus INGESTED through the real pipeline at the same declared width the
    /// server's content-embedding runtime carries, so vector rows really persist.
    /// Hands back the concrete store for row-level probes.
    async fn ingested_server(
        artifact: &ArtifactRef,
    ) -> (HyllaServer, SqliteStorage, tempfile::TempDir) {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // Width BEFORE schema: the vector DDL renders its column from the
        // configured width, so configuring after leaves an unbuilt index.
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure the declared test vector width");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_search_schema()
            .await
            .expect("ensure_search_schema");

        let repo = tempfile::tempdir().expect("repo tempdir");
        std::fs::write(
            repo.path().join("lib.rs"),
            "pub fn greet() -> &'static str {\n    \"hello\"\n}\n",
        )
        .expect("write fixture");
        let blobs = tempfile::tempdir().expect("blob tempdir");
        let pipeline = hylla_ingest::IngestPipeline::<_, hylla_doc::PdfiumDocLoader, _>::new(
            storage.clone(),
            None,
            hylla_blob_fs::FsBlobStore::new(
                camino::Utf8PathBuf::from_path_buf(blobs.path().to_path_buf()).expect("utf8"),
            ),
        )
        .with_language_servers(crate::testing::serverless_languages())
        .with_content_embedding(crate::testing::content_embedding_runtime())
        .with_embedding_units(crate::testing::shipped_embedding_units());
        let report = pipeline
            .ingest(
                &camino::Utf8PathBuf::from_path_buf(repo.path().to_path_buf()).expect("utf8"),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("ingest the fixture through the real pipeline");
        assert!(report.nodes_written > 0, "fixture must be eligible");

        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage.clone()));
        (server, storage, blobs)
    }

    fn published_scope(artifact: &ArtifactRef) -> ScopeBinding {
        ScopeBinding::unrestricted()
            .with_authority(Some(AuthorityBinding {
                artifact: artifact.clone(),
                version_pin: VersionPin::Snapshot(Snapshot::committed(1).unwrap()),
                version_range: None,
                identity: None,
            }))
            .for_published_graph()
            .unwrap()
    }

    #[tokio::test]
    async fn published_graph_search_never_reinforces_even_when_explicitly_requested() {
        let artifact = artifact();
        let (_, storage, _blobs) = ingested_server(&artifact).await;
        let graph = HyllaServer::new(published_scope(&artifact), Arc::new(storage));
        let answer = graph
            .run_search(SearchParams {
                reinforce: true,
                ..params_at("greet", &artifact, "snapshot:1000000")
            })
            .await
            .expect("direct graph search");
        assert!(answer.items.iter().any(|hit| hit.name == "greet"));
        let ids: Vec<_> = answer
            .items
            .into_iter()
            .map(|hit| parse_node_id(hit.id))
            .collect();
        assert!(graph.storage().activations(&ids).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn published_graph_refuses_pending_vectors_before_and_after_embedding_but_not_keywords() {
        use hylla_test_support::fixture_server::{EmbeddingsReply, spawn_embeddings_server};

        let artifact = artifact();
        let (server, storage, blobs) = ingested_server(&artifact).await;
        let published = server.content_embedding().await.unwrap();
        let width = published.dimension();
        // The model's second reply holds the search between its two HEAD checks.
        let writer = std::sync::Mutex::new(Some((
            tokio::runtime::Handle::current(),
            storage.clone(),
            artifact.clone(),
        )));
        let (base, calls) = spawn_embeddings_server(move |call| {
            if call.call == 2 {
                let (rt, db, art) = writer.lock().unwrap().take().unwrap();
                let pending = node_at(
                    &art,
                    "pending.rs",
                    "code.Function",
                    "pendingprobe",
                    Snapshot::committed(2).unwrap(),
                );
                rt.block_on(crate::testing::apply_pending_candidate(
                    &db,
                    &art,
                    vec![pending],
                    vec![],
                ));
            }
            EmbeddingsReply::Vectors(vec![crate::testing::expected_vector(); call.inputs.len()])
        });
        let timeout = std::time::Duration::from_secs(5);
        let client = hylla_llm::OpenAiCompat::bounded(
            format!("{base}/v1"),
            published.model(),
            None,
            timeout,
            timeout,
            hylla_llm::DeclaredWidth {
                width,
                request: false,
            },
        )
        .unwrap();
        let runtime = hylla_ingest::embedding::ContentEmbeddingRuntime::new(
            client,
            *published.guard(),
            *published.token_counter(),
            published.model(),
            width,
            hylla_llm::FallbackPolicy::Reject,
        )
        .unwrap();
        let graph = HyllaServer::with_gdd_wal(
            published_scope(&artifact),
            Arc::new(storage.clone()),
            blobs.path().join("wal"),
            Ok(runtime),
        );
        let query = |mode| SearchParams {
            mode: Some(SearchMode::Named(mode)),
            k: Some(4),
            ..params_at("greet", &artifact, "snapshot:1000000")
        };
        let control = graph
            .run_search(query(SearchModeName::Vector))
            .await
            .unwrap();
        assert!(control.limited.is_none() && !control.items.is_empty());
        assert_eq!(calls.lock().unwrap().len(), 1);

        for (case, mode) in [
            ("during embedding", SearchModeName::Vector),
            ("before vector", SearchModeName::Vector),
            ("before mixed", SearchModeName::Mixed),
        ] {
            let err = graph.run_search(query(mode)).await.unwrap_err();
            assert!(
                err.to_string().contains("an ingest is being stored"),
                "{case}: {err}"
            );
            assert_eq!(calls.lock().unwrap().len(), 2, "{case}");
        }
        assert_eq!(
            storage
                .get_artifact(&artifact)
                .await
                .unwrap()
                .latest_version,
            Snapshot::committed(1).unwrap()
        );
        for (term, visible) in [("greet", true), ("pendingprobe", false)] {
            let answer = graph
                .run_search(params_at(term, &artifact, "snapshot:1000000"))
                .await
                .expect("keyword search stays on the publication");
            assert_eq!(answer.items.iter().any(|hit| hit.name == term), visible);
        }
    }

    /// THE CASCADE'S ACCEPTANCE: ingest → persisted vectors → `run_search` in
    /// vector mode returns them, and the two modes genuinely DIVERGE.
    ///
    /// Divergence is constructed, not hoped for: the query term appears nowhere
    /// in the fixture, so keyword retrieval is empty while vector retrieval
    /// still returns the nearest neighbours. Identical id lists would prove
    /// nothing about which path ran.
    #[tokio::test]
    async fn hylla_search_vector_mode_serves_ingested_vectors_where_keyword_finds_nothing() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/mcp-vector-fixture", "main").expect("artifact");
        let (server, storage, _blobs) = ingested_server(&artifact).await;

        // Row-level truth, never a success report: enumerate the persisted
        // vectors with a `k` strictly greater than any plausible row count.
        let scope = Scope::Artifact(artifact.clone());
        let persisted = hylla_storage::Storage::vector(&storage)
            .expect("corpus opened with vector capability")
            .top_k(
                &crate::testing::expected_vector(),
                std::num::NonZeroU32::new(64).expect("non-zero k"),
                Some(&scope),
            )
            .await
            .expect("enumerate persisted vectors");
        assert!(
            !persisted.is_empty(),
            "the ingest must have left vector rows to search"
        );

        let absent = "zzqvectoronlyprobeterm";
        let keyword = server
            .run_search(params_at(absent, &artifact, "@LATEST"))
            .await
            .expect("keyword search");
        assert!(
            keyword.items.is_empty(),
            "the probe term must be absent from the fixture: {:?}",
            keyword.items
        );

        let vector = server
            .run_search(SearchParams {
                mode: Some(SearchMode::Vector(VectorMode { k: 64 })),
                ..params_at(absent, &artifact, "@LATEST")
            })
            .await
            .expect("vector search over the ingested corpus");

        let mut got: Vec<String> = vector.items.iter().map(|h| h.id.clone()).collect();
        let mut want: Vec<String> = persisted.iter().map(|h| h.id.to_string()).collect();
        got.sort();
        want.sort();
        assert_eq!(got, want, "vector mode must serve the persisted rows");
        assert!(!vector.truncated);
        assert_eq!(vector.next_cursor, None, "top-k is unpaged");
        assert!(
            !vector.approximate,
            "an undeclared server must run the exact path and say so"
        );
        assert!(!keyword.approximate);
    }

    /// Mixed mode over an ingested corpus serves one ranked page from both
    /// halves, each hit naming the half that found it, as the board's mixed
    /// search names it; the keyword hit for the query's own word is among them.
    #[tokio::test]
    async fn hylla_search_mixed_mode_serves_both_halves_and_names_the_half_of_each_hit() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/mcp-mixed-fixture", "main").expect("artifact");
        let (server, _storage, _blobs) = ingested_server(&artifact).await;
        let answer = server
            .run_search(SearchParams {
                mode: Some(SearchMode::Named(SearchModeName::Mixed)),
                k: Some(64),
                ..params_at("greet", &artifact, "@LATEST")
            })
            .await
            .expect("mixed search over the ingested corpus");
        assert!(answer.limited.is_none(), "the meaning half ran: {answer:?}");
        assert_eq!(answer.next_cursor, None, "a top-k is unpaged");
        let wire = serde_json::to_value(&answer).expect("json");
        let vias: Vec<(String, Vec<String>)> = wire["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|hit| {
                let vias = hit["reasons"]
                    .as_array()
                    .unwrap_or_else(|| panic!("every mixed hit says why: {hit}"))
                    .iter()
                    .map(|reason| reason["via"].as_str().expect("via").to_owned())
                    .collect();
                (hit["name"].as_str().expect("name").to_owned(), vias)
            })
            .collect();
        assert!(
            vias.iter()
                .any(|(_, via)| via.contains(&"vector".to_owned())),
            "the meaning half found nothing: {vias:?}"
        );
        assert!(
            vias.iter()
                .any(|(name, via)| name == "greet" && via.contains(&"keyword".to_owned())),
            "the keyword half did not find greet: {vias:?}"
        );
    }

    /// Vector mode over an artifact ingested structural-only
    /// refuses, naming it, instead of answering empty as if nothing matched.
    /// Keyword search still serves it. The control is an embedded artifact in
    /// the SAME corpus, which vector mode answers.
    #[tokio::test]
    async fn hylla_search_vector_mode_refuses_a_structural_only_artifact() {
        let embedded =
            ArtifactRef::new("github.com/hylla-io/mcp-vector-embedded", "main").expect("artifact");
        let (server, storage, blobs) = ingested_server(&embedded).await;
        let structural = ArtifactRef::new("github.com/hylla-io/mcp-vector-structural", "main")
            .expect("artifact");
        let repo = tempfile::tempdir().expect("repo tempdir");
        std::fs::write(
            repo.path().join("lib.rs"),
            "pub fn greet() -> &'static str {\n    \"hello\"\n}\n",
        )
        .expect("write fixture");
        hylla_ingest::IngestPipeline::<_, hylla_doc::PdfiumDocLoader, _>::new(
            storage.clone(),
            None,
            hylla_blob_fs::FsBlobStore::new(
                camino::Utf8PathBuf::from_path_buf(blobs.path().to_path_buf()).expect("utf8"),
            ),
        )
        .with_language_servers(crate::testing::serverless_languages())
        .with_structural_only()
        .ingest(
            &camino::Utf8PathBuf::from_path_buf(repo.path().to_path_buf()).expect("utf8"),
            structural.clone(),
            Snapshot::committed(1).unwrap(),
        )
        .await
        .expect("structural-only ingest");

        let vector = |artifact: &ArtifactRef| SearchParams {
            mode: Some(SearchMode::Vector(VectorMode { k: 64 })),
            ..params_at("greet", artifact, "@LATEST")
        };
        let control = server
            .run_search(vector(&embedded))
            .await
            .expect("the embedded artifact answers vector mode");
        assert!(!control.items.is_empty(), "control: vectors answered");

        let err = server
            .run_search(vector(&structural))
            .await
            .expect_err("vector mode over a structural-only artifact refuses");
        assert!(
            matches!(&err, ToolError::StructuralOnlyArtifact { artifact } if *artifact == structural.to_string()),
            "{err:?}"
        );
        let wire: rmcp::ErrorData = err.into();
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            wire.data.as_ref().and_then(|d| d.get("hylla_error")),
            Some(&serde_json::json!("structural-only-artifact"))
        );

        let keyword = server
            .run_search(params_at("greet", &structural, "@LATEST"))
            .await
            .expect("keyword search serves a structural-only artifact");
        assert!(!keyword.items.is_empty(), "keyword found nothing");
    }

    /// Vector-mode wire hits carry each node's stored kind and name, so a
    /// kind allow-list keeps the allowed kind instead of dropping every hit.
    #[tokio::test]
    async fn hylla_search_vector_mode_hits_carry_the_node_kind_through_the_scope_filter() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/mcp-vector-kind", "main").expect("artifact");
        let (server, storage, _blobs) = ingested_server(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let params = || SearchParams {
            mode: Some(SearchMode::Vector(VectorMode { k: 64 })),
            ..params_at("anything", &artifact, "@LATEST")
        };

        let open = server.run_search(params()).await.expect("vector search");
        assert!(!open.items.is_empty(), "precondition: vectors answered");
        let persisted = hylla_storage::Storage::vector(&storage)
            .expect("vector capability")
            .top_k(
                &crate::testing::expected_vector(),
                std::num::NonZeroU32::new(64).expect("non-zero k"),
                Some(&scope),
            )
            .await
            .expect("enumerate persisted vectors");
        let mut truth = std::collections::HashMap::new();
        for hit in &persisted {
            let node = hylla_storage::Storage::get_node(&storage, &scope, &hit.id)
                .await
                .expect("hit resolves to its node");
            truth.insert(
                hit.id.to_string(),
                (node.core.kind.to_string(), node.core.name.to_string()),
            );
        }
        for item in &open.items {
            assert_eq!(
                Some(&(item.kind.clone(), item.name.clone())),
                truth.get(&item.id),
                "wire hit {} projects its node row",
                item.id
            );
        }

        let allowed = open.items[0].kind.clone();
        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_allow = Some(std::collections::HashSet::from([allowed.clone()]));
        let restricted = HyllaServer::new(binding, Arc::new(storage.clone()))
            .run_search(params())
            .await
            .expect("restricted vector search");
        let want: Vec<&str> = open
            .items
            .iter()
            .filter(|item| item.kind == allowed)
            .map(|item| item.id.as_str())
            .collect();
        assert_eq!(
            restricted
                .items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            want,
            "the allow-list keeps exactly the {allowed} hits"
        );
    }

    /// An undeclared or exact-declared vector search is exact and says so. A
    /// declared approximate one is refused with the store's own typed error:
    /// the store answers exact search only, and exact hits served under the
    /// approximate name would misstate how they were found.
    #[tokio::test]
    async fn hylla_search_vector_mode_refuses_a_declared_approximate_search_by_type() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/mcp-vector-ann", "main").expect("artifact");
        let (server, _storage, _blobs) = ingested_server(&artifact).await;
        let params = || SearchParams {
            mode: Some(SearchMode::Vector(VectorMode { k: 64 })),
            ..params_at("anything", &artifact, "@LATEST")
        };

        let undeclared = server.run_search(params()).await.expect("exact search");
        assert!(!undeclared.approximate);
        assert!(
            !undeclared.items.is_empty(),
            "precondition: the corpus holds vectors a search can answer with"
        );

        let exact_declared = server
            .clone()
            .with_vector_search(hylla_config::VectorSearchDeclaration::Exact)
            .run_search(params())
            .await
            .expect("declared exact search");
        assert!(!exact_declared.approximate);
        let wire = serde_json::to_value(&exact_declared).expect("serialize output");
        assert_eq!(wire["approximate"], serde_json::Value::Bool(false));

        let n = |v| std::num::NonZeroU32::new(v).expect("> 0");
        let index = hylla_model::AnnIndexParams::new(
            n(200),
            n(70),
            n(24),
            1.2,
            hylla_model::NeighborCompression::Float32,
        )
        .expect("valid index parameters");
        let refused = server
            .with_vector_search(hylla_config::VectorSearchDeclaration::Approximate {
                candidates: n(64),
                index,
            })
            .run_search(params())
            .await
            .expect_err("this store answers exact search only");
        let ToolError::Search(hylla_search::SearchError::Storage(
            hylla_storage::StorageError::Backend(cause),
        )) = &refused
        else {
            panic!("expected the store's own refusal, got {refused:?}");
        };
        assert!(
            matches!(
                cause.downcast_ref::<hylla_storage_sqlite::SqliteError>(),
                Some(hylla_storage_sqlite::SqliteError::ApproximateSearchUnavailable)
            ),
            "{cause:?}"
        );
    }

    /// A pin spelled `snapshot:N` where N IS head must SUCCEED — a syntactic
    /// `@LATEST`-only rule would refuse every lagom-pinned spawn.
    #[tokio::test]
    async fn hylla_search_vector_mode_accepts_a_head_equivalent_snapshot_pin() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/mcp-vector-headpin", "main").expect("artifact");
        let (server, _storage, _blobs) = ingested_server(&artifact).await;

        let out = server
            .run_search(SearchParams {
                mode: Some(SearchMode::Vector(VectorMode { k: 64 })),
                ..params_at("anything", &artifact, "snapshot:1000000")
            })
            .await
            .expect("a snapshot pin that resolves to HEAD is honoured");
        assert!(!out.items.is_empty());
    }

    /// `VectorIndex::top_k` takes no snapshot, so a historical pin could only be
    /// answered from HEAD while the caller believes it asked for history.
    #[tokio::test]
    async fn hylla_search_vector_mode_rejects_a_historical_pin() {
        let err = historical_pin_error().await;
        assert!(
            matches!(
                err,
                ToolError::VectorModeUnsupported {
                    refusal: VectorRefusal::VersionPin
                }
            ),
            "expected the typed VersionPin refusal, got {err:?}"
        );
    }

    /// An unpaged top-k could only DROP a carried range or cursor — the
    /// input-was-ignored half of NO SILENT CAPS.
    #[tokio::test]
    async fn hylla_search_vector_mode_rejects_a_carried_range_and_cursor() {
        let artifact = artifact();
        let target = node(&artifact, "t.rs", "code.Function", "combprobe");
        let server = server_with(vec![target], ScopeBinding::unrestricted()).await;

        let range_err = server
            .run_search(SearchParams {
                mode: Some(SearchMode::Vector(VectorMode { k: 4 })),
                version_range: Some("snapshot:1000000..snapshot:1000000".into()),
                ..params_at("combprobe", &artifact, "@LATEST")
            })
            .await
            .expect_err("a carried version_range must be refused, never dropped");
        assert!(
            matches!(
                range_err,
                ToolError::VectorModeUnsupported {
                    refusal: VectorRefusal::VersionRange
                }
            ),
            "got {range_err:?}"
        );

        let cursor_err = server
            .run_search(SearchParams {
                mode: Some(SearchMode::Vector(VectorMode { k: 4 })),
                cursor: Some("opaque".into()),
                ..params_at("combprobe", &artifact, "@LATEST")
            })
            .await
            .expect_err("a carried cursor must be refused, never ignored");
        assert!(
            matches!(
                cursor_err,
                ToolError::VectorModeUnsupported {
                    refusal: VectorRefusal::Cursor
                }
            ),
            "got {cursor_err:?}"
        );
    }

    /// `k` is the caller's explicit bound: zero is a typed refusal, never a
    /// defaulted neighbour count.
    #[tokio::test]
    async fn hylla_search_vector_mode_zero_k_is_a_typed_zero_bound() {
        let artifact = artifact();
        let target = node(&artifact, "t.rs", "code.Function", "kprobe");
        let server = server_with(vec![target], ScopeBinding::unrestricted()).await;

        let err = server
            .run_search(SearchParams {
                mode: Some(SearchMode::Vector(VectorMode { k: 0 })),
                ..params_at("kprobe", &artifact, "@LATEST")
            })
            .await
            .expect_err("k = 0 must be refused");
        assert!(
            matches!(err, ToolError::ZeroBound { field: "mode.k" }),
            "got {err:?}"
        );
    }

    /// No pin reads the latest. The band-1 row the band-2 ingest
    /// closed is absent, exactly as under an explicit `@LATEST`, while an
    /// explicit historical pin still answers from its band.
    #[tokio::test]
    async fn hylla_search_without_a_pin_reads_only_open_windows() {
        let artifact = artifact();
        let old = node_at(
            &artifact,
            "same.rs",
            "code.Function",
            "unpinnedprobeold",
            Snapshot::committed(1).unwrap(),
        );
        let new = node_at(
            &artifact,
            "same.rs",
            "code.Function",
            "unpinnedprobenew",
            Snapshot::committed(2).unwrap(),
        );
        let server = server_with_bands(vec![old, new], ScopeBinding::unrestricted()).await;
        let unpinned = |query: &str| {
            serde_json::from_value::<SearchParams>(serde_json::json!({
                "query": query,
                "artifact_id": artifact.artifact_id.to_string(),
                "branch": artifact.branch.to_string(),
            }))
            .expect("version_pin is optional")
        };

        let names =
            |out: SearchOutput| -> Vec<String> { out.items.into_iter().map(|h| h.name).collect() };
        assert_eq!(
            names(
                server
                    .run_search(unpinned("unpinnedprobenew"))
                    .await
                    .unwrap()
            ),
            vec!["unpinnedprobenew".to_owned()]
        );
        assert!(
            names(
                server
                    .run_search(unpinned("unpinnedprobeold"))
                    .await
                    .unwrap()
            )
            .is_empty(),
            "a closed window never answers an unpinned query"
        );
        assert_eq!(
            names(
                server
                    .run_search(params_at("unpinnedprobeold", &artifact, "snapshot:1000000"))
                    .await
                    .unwrap()
            ),
            vec!["unpinnedprobeold".to_owned()],
            "an explicit pin still reads its band"
        );
    }

    /// Vector mode is HEAD-only, so an absent pin passes the pin gate and
    /// reaches storage — here a vector-less corpus, whose limited answer proves
    /// the call got past the gate.
    #[tokio::test]
    async fn hylla_search_vector_mode_without_a_pin_passes_the_pin_gate() {
        let artifact = artifact();
        let target = node(&artifact, "v.rs", "code.Function", "vectorunpinned");
        let server = server_with(vec![target], ScopeBinding::unrestricted()).await;
        let answer = server
            .run_search(SearchParams {
                version_pin: None,
                mode: Some(SearchMode::Vector(VectorMode { k: 1 })),
                ..params_at("vectorunpinned", &artifact, "@LATEST")
            })
            .await
            .unwrap_or_else(|err| panic!("an absent pin is HEAD, never a pin refusal: {err:?}"));
        assert_eq!(
            answer.limited.map(|limited| limited.kind),
            Some("no-vectors".to_owned())
        );
    }

    /// AC6: an empty `artifact_id` (schema-present but invalid) is a typed
    /// `AuthorityMissing` — resolved before any storage read.
    #[tokio::test]
    async fn hylla_search_empty_artifact_id_is_authority_missing() {
        let server = server_with(Vec::new(), ScopeBinding::unrestricted()).await;
        let err = server
            .run_search(SearchParams {
                artifact_id: String::new(),
                ..params_at("x", &artifact(), "@LATEST")
            })
            .await
            .expect_err("empty artifact_id must fail loud");
        assert!(matches!(
            err,
            ToolError::Scope(crate::McpError::AuthorityMissing { .. })
        ));
    }

    /// AC2/AC6: pin band N cannot see a node minted at band N+1.
    #[tokio::test]
    async fn hylla_search_pin_n_cannot_see_n_plus_1() {
        let artifact = artifact();
        let n1 = node_at(
            &artifact,
            "one.rs",
            "code.Function",
            "pinprobeterm",
            Snapshot::committed(1).unwrap(),
        );
        let n2 = node_at(
            &artifact,
            "two.rs",
            "code.Function",
            "pinprobeterm",
            Snapshot::committed(2).unwrap(),
        );
        let server =
            server_with_bands(vec![n1.clone(), n2.clone()], ScopeBinding::unrestricted()).await;

        let at_1 = server
            .run_search(params_at("pinprobeterm", &artifact, "snapshot:1000000"))
            .await
            .expect("search at band 1");
        let ids_1: Vec<_> = at_1.items.iter().map(|h| h.id.clone()).collect();
        assert_eq!(
            ids_1,
            vec![n1.core.id.to_string()],
            "band-1 pin sees only the band-1 node, never the band-2 successor"
        );

        let at_2 = server
            .run_search(params_at("pinprobeterm", &artifact, "@LATEST"))
            .await
            .expect("search at HEAD");
        assert_eq!(at_2.items.len(), 2, "@LATEST (band 2) sees both");
    }

    /// AC6: branch A cannot see branch B's node.
    #[tokio::test]
    async fn hylla_search_branch_a_cannot_see_branch_b() {
        let main = artifact();
        let dev = ArtifactRef::new("github.com/hylla-io/mcp-search-fixture", "dev").unwrap();
        let on_main = node(&main, "m.rs", "code.Function", "branchprobeterm");
        let on_dev = node(&dev, "d.rs", "code.Function", "branchprobeterm");
        let server = server_with_bands(
            vec![on_main.clone(), on_dev.clone()],
            ScopeBinding::unrestricted(),
        )
        .await;

        let out = server
            .run_search(params_at("branchprobeterm", &main, "@LATEST"))
            .await
            .expect("search on main");
        let ids: Vec<_> = out.items.iter().map(|h| h.id.clone()).collect();
        assert_eq!(
            ids,
            vec![on_main.core.id.to_string()],
            "a main-bound search never surfaces a dev node"
        );
    }

    /// AC6: an in-flight GDD working row never surfaces in a committed-pinned
    /// search.
    #[tokio::test]
    async fn hylla_search_working_row_never_surfaces() {
        let artifact = artifact();
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        storage.ensure_search_schema().await.expect("search schema");
        let scope = Scope::Artifact(artifact.clone());
        // Committed, located node so a first-edit advance has a real open row.
        let mut seed = make_located_node(
            &artifact,
            "wip.rs",
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        seed.core.name = "committedsearchname".into();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![seed.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed");
        // In-flight working edit renaming it — never a committed row.
        let mut wip = make_located_node(&artifact, "wip.rs", 0, REGION_HEX);
        wip.core.name = "workinginflightname".into();
        storage
            .advance_working(WorkingAdvance {
                node: wip,
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_HEX).unwrap(),
            })
            .await
            .expect("advance working");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let out = server
            .run_search(params_at("workinginflightname", &artifact, "@LATEST"))
            .await
            .expect("search");
        assert!(
            out.items.is_empty(),
            "the working-band edit's name must never match a committed-pinned read"
        );
    }

    /// Drains the snapshot-honoring node read at `at` and returns the row for
    /// `id` — the oracle [`read_node_at`] must agree with at every pin.
    async fn storage_row_at(
        storage: &SqliteStorage,
        scope: &Scope,
        id: &hylla_model::NodeId,
        at: hylla_model::SnapshotPredicate,
    ) -> Option<Node> {
        let mut rows = storage.nodes(hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(at),
            ..Default::default()
        });
        while let Some(row) = rows.next().await {
            let row = row.expect("node row");
            if &row.core.id == id {
                return Some(row);
            }
        }
        None
    }

    /// Storage owns the band rule: `read_node_at` answers exactly what the node
    /// read yields for its pin. Three fixture arms — a legacy band-0 raw row, a
    /// committed row, and that row's scaled in-flight overlay opened through
    /// `advance_working_set` — read at the working pin and at a committed pin,
    /// where the storage rule differs (the overlay resolves at the working pin
    /// and is excluded at the committed one; the legacy raw row is kept at both).
    #[tokio::test]
    async fn read_node_at_answers_exactly_what_the_storage_read_yields_at_each_pin() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");

        // Legacy raw content below SCALE and off a boundary. Applied first:
        // `apply` is forward-only per artifact+branch.
        let legacy = node_at(
            &artifact,
            "legacy.rs",
            "code.Function",
            "legacyname",
            Snapshot::new(7),
        );
        let legacy_id = legacy.core.id.clone();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![legacy],
                edges: Vec::new(),
            })
            .await
            .expect("apply legacy");

        // Committed, located row so a first-edit advance has a real open row.
        let mut seed = make_located_node(
            &artifact,
            "wip.rs",
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        seed.core.name = "committedname".into();
        let seed_id = seed.core.id.clone();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![seed],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed");

        let mut wip = make_located_node(&artifact, "wip.rs", 0, REGION_HEX);
        wip.core.name = "workinginflightname".into();
        let report = storage
            .advance_working_set(vec![WorkingSetOp::Advance(WorkingAdvance {
                node: wip,
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_HEX).unwrap(),
            })])
            .await
            .expect("advance working set");
        let working_pin = report[0].new_snapshot;

        for (label, at) in [
            (
                "working pin",
                hylla_model::SnapshotPredicate::at(working_pin),
            ),
            (
                "committed pin",
                hylla_model::SnapshotPredicate::at(Snapshot::committed(1).unwrap()),
            ),
        ] {
            for id in [&seed_id, &legacy_id] {
                let expected = storage_row_at(&storage, &scope, id, at).await;
                let actual = read_node_at(&storage, &scope, id, at).await.ok();
                assert_eq!(
                    actual.map(|n| (n.core.id, n.core.name)),
                    expected.map(|n| (n.core.id, n.core.name)),
                    "at the {label}, read_node_at must answer exactly what the storage read yields for {id}"
                );
            }
        }
    }

    /// AC5: a bound server refuses an out-of-scope artifact with the typed
    /// refusal — the binding-match path is exercised end-to-end.
    #[tokio::test]
    async fn hylla_search_bound_server_refuses_out_of_scope_artifact() {
        let artifact = artifact();
        let target = node(&artifact, "t.rs", "code.Function", "boundprobeterm");
        let binding = AuthorityBinding {
            artifact: artifact.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: None,
        };
        let scope = ScopeBinding::unrestricted().with_authority(Some(binding));
        let server = server_with(vec![target], scope).await;

        let err = server
            .run_search(SearchParams {
                artifact_id: "github.com/me/OTHER".into(),
                ..params_at("boundprobeterm", &artifact, "@LATEST")
            })
            .await
            .expect_err("a bound server must refuse another artifact");
        assert!(matches!(
            err,
            ToolError::Scope(crate::McpError::ArtifactOutOfScope { .. })
        ));
    }

    /// Vector search is HEAD-only, so its HEAD check must ask for `@LATEST`
    /// explicitly: an absent pin resolves to a bound spawn's own ceiling, which
    /// would always "match" and let a spawn bound behind HEAD read past it.
    #[tokio::test]
    async fn hylla_search_vector_mode_refuses_a_bound_spawn_behind_head_with_no_pin() {
        let artifact = artifact();
        let old = node_at(
            &artifact,
            "old.rs",
            "code.Function",
            "ceilingprobe",
            Snapshot::committed(1).unwrap(),
        );
        let new = node_at(
            &artifact,
            "new.rs",
            "code.Function",
            "ceilingprobe",
            Snapshot::committed(2).unwrap(),
        );
        let binding = AuthorityBinding {
            artifact: artifact.clone(),
            version_pin: VersionPin::Snapshot(Snapshot::committed(1).unwrap()),
            version_range: None,
            identity: None,
        };
        let scope = ScopeBinding::unrestricted().with_authority(Some(binding));
        let err = server_with_bands(vec![old, new], scope)
            .await
            .run_search(SearchParams {
                mode: Some(SearchMode::Vector(VectorMode { k: 4 })),
                version_pin: None,
                ..params_at("ceilingprobe", &artifact, "@LATEST")
            })
            .await
            .expect_err("a spawn bound behind HEAD must never reach the HEAD vector index");
        assert!(
            matches!(
                err,
                ToolError::Scope(crate::McpError::SnapshotBoundExceeded { .. })
            ),
            "expected the ceiling refusal, got {err:?}"
        );
    }

    #[test]
    fn parse_node_id_round_trips_a_raw_string() {
        let artifact = artifact();
        let id = NodeIdBuilder::new(&artifact).segment("a.rs").build();
        let parsed = parse_node_id(id.to_string());
        assert_eq!(parsed, id);
    }

    /// A node like [`node`] but carrying a `veracity` fact (Wt4 blend input).
    fn node_veracity(
        artifact: &ArtifactRef,
        segment: &str,
        name: &str,
        veracity: Option<f32>,
    ) -> Node {
        let mut n = node(artifact, segment, "code.Function", name);
        n.core.veracity = veracity;
        n
    }

    /// The blend's `g(veracity)` factor, end-to-end through the MCP tool over real SQLite:
    /// a retracted paper (`veracity 0.0`) drops BELOW an otherwise-equal-scored
    /// clean hit once the weighted blend gates it.
    #[tokio::test]
    async fn hylla_search_ranks_a_retracted_hit_below_an_equal_clean_hit() {
        let artifact = artifact();
        // Identical FTS text ⇒ identical bm25 relevance; veracity differs only.
        let retracted = node_veracity(&artifact, "retracted.rs", "veracityrankterm", Some(0.0));
        let clean = node_veracity(&artifact, "clean.rs", "veracityrankterm", None);
        let server = server_with(
            vec![retracted.clone(), clean.clone()],
            ScopeBinding::unrestricted(),
        )
        .await;

        let out = server
            .run_search(params_at("veracityrankterm", &artifact, "@LATEST"))
            .await
            .expect("weighted search");
        assert_eq!(out.items.len(), 2);
        assert_eq!(
            out.items[0].id,
            clean.core.id.to_string(),
            "the clean hit must outrank the retracted (veracity 0) one"
        );
        assert_eq!(out.items[1].id, retracted.core.id.to_string());
    }

    /// Vector mode ranks through the same blend as keyword: over real SQLite, a
    /// refuted node at the SAME distance as a clean one is served below it,
    /// though the index's own tie-break serves it first.
    #[tokio::test]
    async fn hylla_search_vector_mode_ranks_a_refuted_hit_below_an_equal_distance_clean_hit() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure the declared test vector width");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_search_schema()
            .await
            .expect("ensure_search_schema");
        let mut refuted = node_veracity(&artifact, "a_refuted.rs", "refutedvec", Some(0.0));
        let mut clean = node_veracity(&artifact, "b_clean.rs", "cleanvec", None);
        refuted.core.content = Some("refuted body".into());
        clean.core.content = Some("clean body".into());
        let writes: Vec<hylla_storage::EmbeddingWrite> = [&refuted, &clean]
            .iter()
            .map(|n| hylla_storage::EmbeddingWrite {
                node_id: n.core.id.clone(),
                facet: hylla_storage::EmbeddingFacet::Content,
                expected_snapshot_start: n.version.snapshot_start,
                expected_content_fingerprint: n.core.content_fingerprint(),
                // The server's test embedder answers every query with this
                // vector, so both nodes sit at the same distance from it.
                outcome: hylla_storage::EmbeddingOutcome::Embedded(
                    crate::testing::expected_vector(),
                ),
            })
            .collect();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![refuted.clone(), clean.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        hylla_search::vector::apply_embedding_outcomes(&storage, &scope, writes)
            .await
            .expect("seed embeddings");

        let raw = hylla_search::vector_search(
            &storage,
            &crate::testing::expected_vector(),
            std::num::NonZeroU32::new(8).expect("non-zero"),
            Some(&scope),
            hylla_model::VectorSearchMode::Exact,
        )
        .await
        .expect("raw top-k");
        assert_eq!(
            raw.iter().map(|h| h.id.clone()).collect::<Vec<_>>(),
            vec![refuted.core.id.clone(), clean.core.id.clone()],
            "control: unblended, the index serves the refuted node first"
        );
        assert_eq!(raw[0].score, raw[1].score, "control: equal distance");

        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let out = server
            .run_search(SearchParams {
                mode: Some(SearchMode::Vector(VectorMode { k: 8 })),
                ..params_at("anything", &artifact, "@LATEST")
            })
            .await
            .expect("vector search");
        assert_eq!(
            out.items.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
            vec![clean.core.id.as_str(), refuted.core.id.as_str()],
            "the refuted node is demoted by rank and still served"
        );
        assert!(out.items[1].score < out.items[0].score);
    }

    /// OQ8 reinforce-on-served: omitting `reinforce` on the wire preserves the
    /// established default and each call bumps every SERVED id exactly once.
    #[tokio::test]
    async fn hylla_search_omitted_reinforce_defaults_on_and_records_once_per_call() {
        let artifact = artifact();
        let target = node(&artifact, "served.rs", "code.Function", "reinforceprobe");
        let server = server_with(vec![target.clone()], ScopeBinding::unrestricted()).await;

        for _ in 0..2 {
            let params = serde_json::from_value::<SearchParams>(serde_json::json!({
                "query": "reinforceprobe",
                "artifact_id": artifact.artifact_id,
                "branch": artifact.branch,
                "version_pin": "@LATEST",
            }))
            .expect("wire params without reinforce deserialize");
            assert!(params.reinforce, "omitted reinforce must default on");
            let out = server.run_search(params).await.expect("search");
            assert_eq!(out.items.len(), 1);
        }

        let acts = server
            .storage()
            .activations(std::slice::from_ref(&target.core.id))
            .await
            .expect("activations read");
        assert_eq!(
            acts.get(&target.core.id).map(|a| a.usage_count),
            Some(2),
            "two searches each serving the hit ⇒ usage_count 2"
        );
    }

    /// At the WIRE: an exploration pick reaches the caller
    /// saying it is one. A field the pipeline sets and the DTO drops would let
    /// an agent read an explored hit as a scored one, which is the silent cap
    /// the rule names.
    #[tokio::test]
    async fn an_exploration_pick_reaches_the_caller_marked_as_one() {
        let artifact = artifact();
        let term = "explorewireterm";
        let nodes: Vec<Node> = (0..8)
            .map(|i| {
                node(
                    &artifact,
                    &format!("explore{i}.rs"),
                    "code.Function",
                    // The term as its own token, and a name that is never the
                    // query itself, so every hit stays in the blended tier.
                    &format!("{term} sym{i}"),
                )
            })
            .collect();
        let server = server_with(nodes.clone(), ScopeBinding::unrestricted()).await;

        // Everything but the last node is heavily served, so exactly one
        // candidate carries a meaningful exploration bid.
        let warm: Vec<hylla_model::NodeId> = nodes[..7]
            .iter()
            .flat_map(|n| std::iter::repeat_n(n.core.id.clone(), 60))
            .collect();
        server
            .storage()
            .record_activation(&warm, Snapshot::committed(1).unwrap())
            .await
            .expect("seed activations");

        let out = server
            .run_search(SearchParams {
                reinforce: false,
                ..params_at(term, &artifact, "@LATEST")
            })
            .await
            .expect("search");
        assert_eq!(out.items.len(), 8, "control: the whole set is served");
        let explored: Vec<&SearchHitDto> = out
            .items
            .iter()
            .filter(|hit| hit.explored == Some(true))
            .collect();
        assert_eq!(
            explored.len(),
            1,
            "exactly one reserved position was filled by exploration"
        );
        assert_eq!(explored[0].id, nodes[7].core.id.to_string());

        let wire = serde_json::to_value(&out).expect("serialize");
        assert_eq!(
            wire["items"]
                .as_array()
                .expect("items")
                .iter()
                .filter(|item| item.get("explored").is_some())
                .count(),
            1,
            "the mark must survive serialization, and only where it applies"
        );
    }

    /// MCPR-1: an explicitly non-reinforcing search returns the same live hit
    /// while leaving a pre-existing activation row byte-for-byte unchanged.
    #[tokio::test]
    async fn hylla_search_reinforce_false_leaves_activation_state_unchanged() {
        let artifact = artifact();
        let target = node(
            &artifact,
            "non-reinforcing.rs",
            "code.Function",
            "noreinforceprobe",
        );
        let server = server_with(vec![target.clone()], ScopeBinding::unrestricted()).await;
        server
            .storage()
            .record_activation(
                std::slice::from_ref(&target.core.id),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("seed activation");
        let before = server
            .storage()
            .activations(std::slice::from_ref(&target.core.id))
            .await
            .expect("activation before search");

        let out = server
            .run_search(SearchParams {
                reinforce: false,
                ..params_at("noreinforceprobe", &artifact, "@LATEST")
            })
            .await
            .expect("non-reinforcing search");
        assert_eq!(out.items.len(), 1, "the read result remains available");

        let after = server
            .storage()
            .activations(std::slice::from_ref(&target.core.id))
            .await
            .expect("activation after search");
        assert_eq!(
            after, before,
            "reinforce=false must not insert, increment, or restamp activation"
        );
    }

    /// De-dup on reinforce: a node served MULTIPLE times in one page (here via
    /// the imports facet, which emits one hit per matching `imports` edge — so
    /// an importer with two edges to same-named packages appears twice) is
    /// reinforced by EXACTLY ONE, not once per duplicate. Usage is a per-node
    /// retrieval fact, not per-edge; without the `run_search` de-dup the raw
    /// `served_ids` slice would double-count through `record_activation`.
    #[tokio::test]
    async fn hylla_search_reinforces_a_multiply_served_node_by_exactly_one() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // One importer, two DISTINCT package nodes that share the display name
        // "dedupglamour", each reached by its own `imports` edge from the
        // importer — the imports facet matches BOTH edges and returns the
        // importer twice.
        let importer = node(&artifact, "importer.rs", "file.Source", "importer.rs");
        let pkg_a = node(&artifact, "pkg-a", "code.Import", "dedupglamour");
        let pkg_b = node(&artifact, "pkg-b", "code.Import", "dedupglamour");
        let imports_edge = |to: &Node| Edge {
            from: importer.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        };

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_search_schema()
            .await
            .expect("ensure_search_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), pkg_a.clone(), pkg_b.clone()],
                edges: vec![imports_edge(&pkg_a), imports_edge(&pkg_b)],
            })
            .await
            .expect("apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let out = server
            .run_search(SearchParams {
                imports: Some("dedupglamour".into()),
                ..params_at("", &artifact, "@LATEST")
            })
            .await
            .expect("imports-facet search");
        assert!(
            out.items.len() >= 2,
            "the importer must be served once per matching imports edge (>=2), \
             so the de-dup is actually exercised"
        );

        let acts = server
            .storage()
            .activations(std::slice::from_ref(&importer.core.id))
            .await
            .expect("activations read");
        assert_eq!(
            acts.get(&importer.core.id).map(|a| a.usage_count),
            Some(1),
            "a node served twice in one page reinforces usage_count by exactly 1"
        );
    }

    /// OQ8 audit-honesty: a hit the storage page truncated away (never served)
    /// is NOT reinforced — only the served page's ids get a row.
    #[tokio::test]
    async fn hylla_search_does_not_reinforce_budget_elided_hits() {
        let artifact = artifact();
        let total = 25;
        let mut nodes = Vec::with_capacity(total);
        for i in 0..total {
            let mut n = node(&artifact, &format!("elide{i}.rs"), "code.Function", "x");
            n.core.name = "elideprobeterm".into();
            nodes.push(n);
        }
        let all_ids: Vec<_> = nodes.iter().map(|n| n.core.id.clone()).collect();
        let server = server_with(nodes, ScopeBinding::unrestricted()).await;

        let out = server
            .run_search(params_at("elideprobeterm", &artifact, "@LATEST"))
            .await
            .expect("search");
        assert!(out.truncated, "25 hits must overflow one page");

        // Exactly the served page's ids were reinforced — the elided remainder
        // has no activation row (never fabricated, never served).
        let acts = server
            .storage()
            .activations(&all_ids)
            .await
            .expect("activations read");
        assert_eq!(
            acts.len(),
            out.items.len(),
            "only the {} served hits are reinforced, not all {total}",
            out.items.len()
        );
        assert!(acts.len() < total, "some hits were elided, not reinforced");
    }

    /// OQ8 write-surface isolation: a scope-filtered-OUT hit is never served,
    /// so it is never reinforced even though it matched the query.
    #[tokio::test]
    async fn hylla_search_does_not_reinforce_scope_filtered_hits() {
        let artifact = artifact();
        let hidden = node(&artifact, "hidden.rs", "code.Class", "scopefilterreinforce");
        let id = hidden.core.id.clone();
        let mut scope = ScopeBinding::unrestricted();
        scope.kinds_allow = Some(std::collections::HashSet::from([String::from(
            "code.Function",
        )]));
        let server = server_with(vec![hidden], scope).await;

        let out = server
            .run_search(params_at("scopefilterreinforce", &artifact, "@LATEST"))
            .await
            .expect("search");
        assert!(out.items.is_empty(), "the code.Class hit is scope-filtered");

        let acts = server
            .storage()
            .activations(std::slice::from_ref(&id))
            .await
            .expect("activations read");
        assert!(
            acts.is_empty(),
            "a hit filtered out before serving must never be reinforced"
        );
    }
}
