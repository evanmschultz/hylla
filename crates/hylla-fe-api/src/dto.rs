//! Typed wire shapes for [`crate::api::FeApi`].
//!
//! The FE contract is a set of typed
//! DTOs, not a stringly JSON blob. Where `hylla-model`/`hylla-search`
//! already carry a real domain shape with `Serialize`/`Deserialize` (`Node`,
//! `Edge`, `SearchQuery`, `SearchHit`, `Page<T>`,
//! `hylla_search::analytics::{GraphStats, ConceptGroup}`), this module reuses
//! that type directly rather than inventing a parallel look-alike DTO — the
//! rule this workspace holds every crate to. What's defined here is only
//! the FE-specific COMPOSITE shapes those crates have no reason to know
//! about: an artifact-picker summary, a graph-view request/response
//! envelope (decl-level filtering + folding + concept-group info), a
//! node-detail envelope, and the sync ingest request/summary shapes.
//!
//! **These serde field names ARE the wire** — the FE TypeScript mirrors them
//! byte-for-byte, so a field rename is a breaking wire change by design (no
//! `serde(alias)`/`serde(rename)` bridge is permitted — clean break).
//! `concept_groups` deliberately does NOT reuse the
//! network-science term this type vacated: that term denotes a TOPOLOGY-ONLY
//! vertex subset, whereas these groups are minted by embeddings prefilter +
//! LLM verdict and their members may share no edges at all.

use camino::Utf8PathBuf;
use hylla_ingest::ContentRuntimeError;
use hylla_model::{ArtifactRef, Edge, ModelError, Node, NodeId, Scope};
use hylla_storage::{ArtifactMeta, StorageError};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use thiserror::Error;

pub use hylla_search::analytics::{
    DECL_LEVEL_EXCLUDED_KINDS, FlowCappedHub, FlowEdge, FlowMode, FlowNode, FlowRequest, FlowSide,
    FlowTruncation, FlowView, GraphExclusions, GraphNode, GraphStep, GraphView, GraphViewEdge,
    MissingEnd, NoSourceReason, NodeSource, StepDirection, StepItem, StepRelation, StepRequest,
    passes_decl_level_filter,
};

/// Every way an [`crate::api::FeApi`] call can fail.
///
/// A thin typed wrapper over the two failure sources this crate's methods
/// actually hit (`hylla_storage`/`hylla_search`) plus the FE-facing lookup
/// failures this crate itself introduces — never string-matched by callers,
/// per the workspace error policy.
#[derive(Debug, Error)]
pub enum FeError {
    /// A storage-port call failed; branch on the wrapped variant.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// A `hylla-search` projection call failed.
    #[error(transparent)]
    Search(#[from] hylla_search::SearchError),
    /// An `ArtifactRef`/other domain-value construction failed on FE input.
    #[error(transparent)]
    InvalidInput(#[from] ModelError),
    /// A FE-supplied `version` release string was not a `major.minor.patch`
    /// the decimal release number holds. Parsed UP-FRONT (before any ingest
    /// write) via the shared [`hylla_model::release::Version::parse_semver`] — the exact
    /// encoding CLI/MCP use — so a malformed identity strands no rows and a
    /// well-formed one records byte-identically (one encoding per column).
    #[error(transparent)]
    ReleaseVersion(#[from] hylla_model::release::SemverParseError),
    /// The ingest SNAPSHOT is not COMMITTED — not a NON-NEGATIVE integer
    /// multiple of [`hylla_model::Snapshot::SCALE`]. Covers BOTH non-committed
    /// shapes, parity with `hylla_ingest::pipeline`'s gate:
    /// a WORKING sub-sequence (`value % SCALE != 0` — a GDD edit session's
    /// shape) AND a NEGATIVE multiple of SCALE
    /// (e.g. `Snapshot::new(-SCALE)` — `is_working()` is FALSE for it, yet it is
    /// not a committed band; `apply`'s working-band reject gives it NO
    /// protection, so it would land rows then silently fail to advance the
    /// band-truncated head). Rejected UP-FRONT, before any `apply`/advance
    /// write, so the raw forward guard (`is_forward_from`) stays coherent with
    /// the band-aware atomic `advance_artifact_latest_version` (on committed
    /// values raw-compare ≡ band-compare). Ingest-count semantics: committed =
    /// non-negative integer × SCALE.
    #[error(
        "ingest snapshot {attempted} is not committed (not a non-negative integer multiple of {scale})"
    )]
    NonCommittedSnapshot {
        /// The rejected non-committed snapshot value.
        attempted: i64,
        /// The scale factor: a committed snapshot is a non-negative multiple.
        scale: i64,
    },
    /// The artifact's PERSISTED `latest_version` read at the forward guard is
    /// itself NOT COMMITTED — a working sub-sequence or a negative multiple of
    /// [`hylla_model::Snapshot::SCALE`]. A polluted/legacy head, only reachable
    /// via a raw out-of-band `upsert_artifact` (the atomic advance refuses
    /// working bands). Admitting it breaks the raw-value forward guard: a stale
    /// non-committed head lets the `>` compare pass a same-band committed
    /// re-ingest that then REWRITES rows in place. Fail-loud rather than trust a
    /// corrupt head. MIRRORS `hylla_ingest::pipeline`'s `NonCommittedMeta` gate
    /// (M-D1b ruling 3).
    #[error(
        "artifact's recorded latest_version {current} is not committed (not a non-negative integer multiple of {scale})"
    )]
    NonCommittedMeta {
        /// The non-committed `latest_version` value read from the artifact row.
        current: i64,
        /// The scale factor: a committed snapshot is a non-negative multiple.
        scale: i64,
    },
    /// The ingest carried embeddable content but no content-embedding
    /// declaration. MIRRORS `hylla_ingest::IngestError::MissingEmbeddingDeclaration`
    /// as its OWN variant rather than folding into [`FeError::Storage`]: the
    /// caller's declaration is missing, so this is INVALID FE INPUT, not a
    /// storage-backend failure, and the FE must be able to branch on it without
    /// string-matching. Zero nodes published.
    #[error(
        "ingest rejected: {eligible_nodes} node(s) carry embeddable content but no content-embedding declaration is present; declare an embedding provider, model and dimension"
    )]
    MissingEmbeddingDeclaration {
        /// Nodes carrying embeddable content in the rejected ingest.
        eligible_nodes: usize,
    },
    /// A content-embedding declaration was PRESENT and its route did not
    /// resolve. Distinct from [`FeError::MissingEmbeddingDeclaration`]: an
    /// operator told to add a declaration that already exists chases the wrong
    /// fix. Caller configuration, not a storage-backend fault. The resolver's
    /// own typed error is the payload, so a caller branches on it directly
    /// instead of downcasting it back out of a boxed chain. `Arc` because a
    /// `&self` ingest hands the SAME non-`Clone` error to every caller. Zero
    /// nodes published.
    ///
    /// SEALED: no other crate can mint it, and production mints it only in
    /// [`crate::api::FeApi::ingest_start`], from the resolution its host handed
    /// [`crate::api::LiveFeApi::with_content_embedding`], so the cause an
    /// operator reads is always the one the resolver produced. An outside crate
    /// minting it could name an unset key variable while the real failure was
    /// the corpus width — the wrong-fix chase this variant exists to prevent.
    ///
    /// ```compile_fail
    /// use hylla_fe_api::{ContentRuntimeError, FeError};
    /// use std::sync::Arc;
    /// let _ = FeError::UnresolvableContentEmbedding(Arc::new(
    ///     ContentRuntimeError::CorpusWidthUnresolved,
    /// ));
    /// ```
    ///
    /// Control — a doctest compiles as an EXTERNAL crate; from that same
    /// position an unsealed variant builds, so the block above fails for the
    /// seal and not for a broken import:
    ///
    /// ```
    /// use hylla_fe_api::FeError;
    /// let _ = FeError::IngestRunNotFound("id".into());
    /// ```
    #[error("content-embedding declaration unresolvable: {0}")]
    #[non_exhaustive]
    UnresolvableContentEmbedding(Arc<ContentRuntimeError>),
    /// A walked code language's declared server cannot run. Caller
    /// configuration: installing the server is the fix, and the payload names
    /// every candidate tried with its install hint. Zero nodes published.
    #[error(transparent)]
    LanguageServerMissing(hylla_ingest::LanguageServerMissing),
    /// A running server lacks a required executable; no graph is published.
    #[error(transparent)]
    MissingServerExecutable(Box<hylla_ingest::MissingServerExecutable>),
    /// The walk found files Hylla cannot parse. Caller's to fix with the
    /// call's ignore list; zero nodes published.
    #[error(transparent)]
    Unparseable(hylla_ingest::Unparseable),
    /// The walk found code in a language the settings do not declare. Caller's
    /// to fix with the call's ignore list or a declaration; zero nodes
    /// published.
    #[error(transparent)]
    UnsupportedLanguage(hylla_ingest::UnsupportedLanguage),
    /// The walk found more than one kind of refusal, every one named with one
    /// ignore list that leaves all of it out. Caller's to fix; zero nodes
    /// published.
    #[error(transparent)]
    Refused(Box<hylla_ingest::Refused>),
    /// The walk found kinds the declared type does not cover. Caller's to fix;
    /// zero nodes published.
    #[error(transparent)]
    TypeDoesNotCover(hylla_ingest::TypeDoesNotCover),
    /// The ingest would split at a size the declared type does not declare.
    /// Caller's to fix, the type or the size; zero nodes published.
    #[error(transparent)]
    TypeSplitMismatch(hylla_ingest::TypeSplitMismatch),
    /// The artifact holds an open GDD edit session, so the ingest refused with
    /// nothing written. The request is sound and the server healthy; the
    /// conflict is with the artifact's own state, which the user ends by
    /// saving or dropping the edits.
    #[error(transparent)]
    EditSessionOpen(hylla_ingest::EditSessionOpen),
    /// An unpublished ingest conflicts with the new request.
    #[error("{0}")]
    InterruptedConflict(String),
    /// Files a text route reached are not what the route says: not UTF-8, a
    /// `.jsonl` line that is not one JSON value, or a character longer than
    /// the declared size. Caller's to fix, the file or the ignore list; zero
    /// nodes published.
    #[error(transparent)]
    TextRoute(hylla_ingest::TextRouteRefusal),
    /// An over-size unit cannot be split at the declared size: a `_N` id
    /// another node already carries, or one character longer than the size.
    /// Caller's to fix, the size or a name; zero nodes published.
    #[error(transparent)]
    Split(hylla_ingest::SplitError),
    /// A declared ignore pattern is not gitignore syntax.
    #[error(transparent)]
    CallIgnore(#[from] hylla_ingest::CallIgnoreError),
    /// This host holds no store to read artifact types and prompt sets from,
    /// so no ingest declaration can be checked. Refused rather than ingested
    /// unchecked.
    #[error(
        "this host has no settings store, so an ingest's type and prompt set cannot be checked"
    )]
    IngestDeclarationUnavailable,
    /// The host's language-server declarations could not be read.
    #[error("read the declared language servers ingest detects: {0}")]
    LanguageServerDeclarations(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The host's per-language embedding-unit declarations could not be read.
    #[error("read the declared per-language embedding units: {0}")]
    UnitDeclarations(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The stored skip-list row is malformed or holds a literal that can never
    /// match: the operator's to fix, and the message names the key. Raised
    /// before any write.
    #[error("read the declared ingest skip list: {0}")]
    SkipListDeclaration(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The skip-list row could not be read at all. Raised before any write.
    #[error("read the declared ingest skip list: {0}")]
    SkipListRead(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The declared `ingest.wait` is malformed or out of range: the operator's
    /// to fix, and the message names the key.
    #[error("read the declared ingest wait: {0}")]
    IngestWaitDeclaration(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The `ingest.wait` row could not be read at all.
    #[error("read the declared ingest wait: {0}")]
    IngestWaitRead(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The profile this artifact is summarized under cannot serve it — an
    /// undeclared profile, or one holding no body at a coordinate the taxonomy
    /// requires. Raised BEFORE any write, because a body discovered missing
    /// after publication leaves a graph only partly summarizable and nothing to
    /// say which nodes those are.
    ///
    /// The OPERATOR'S own declaration, and their edit to make: see
    /// [`Self::PromptProfileFault`] for the other half of the same gate.
    #[error("{0}")]
    PromptProfile(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The same gate could not REACH an answer: `settings.db` refused, the
    /// driver errored, or the node-type declaration did not read.
    ///
    /// Split from [`Self::PromptProfile`] because the two take different
    /// statuses. A locked store reported as the caller's refused declaration
    /// sends an operator editing prompt bodies against a fault no edit reaches,
    /// and the sibling `UnitDeclarations` in the same function already answers
    /// a store fault correctly.
    #[error("the prompt profile this artifact is summarized under could not be checked: {0}")]
    PromptProfileFault(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The checkout this ingest's root-relative path ids resolve against could
    /// not be recorded. LOUD, not best-effort: without the row every later GDD
    /// leg on the artifact refuses, so a success returned here would tell the
    /// operator an artifact is editable when it is not.
    #[error("record the checkout this artifact's path ids are relative to: {0}")]
    ArtifactRoot(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The ingest ROOT does not name a directory. CALLER input — the FE user
    /// types this path — so letting it reach the walk renders it as an opaque
    /// storage-backend error the response mapper answers `500`, sending an
    /// operator to file a bug instead of correcting the path. Refused BEFORE
    /// any storage call, so nothing is stranded.
    ///
    /// Matches a stat-able non-directory plus `NotFound`, `NotADirectory` and
    /// `InvalidFilename`. `PermissionDenied` and every other kind is a real
    /// environment fault and keeps its `500`, so no server fault is downgraded
    /// to caller input. Among the kinds a caller COULD fix by retyping, two
    /// NAMED ones are deliberately left at `500` rather than claimed: a symlink
    /// cycle, because
    /// `ErrorKind::FilesystemLoop` is unstable (`io_error_more`) on the pinned
    /// stable toolchain and cannot be named; and `InvalidInput`, which an
    /// interior NUL reaches `std::fs::metadata` as through the `CString`
    /// conversion, but which is not exclusively a caller fault and would drag
    /// unrelated server faults down to `400`. The check races the walk — a root
    /// removed in between still answers `500` — accepted for a user-typed path.
    ///
    /// `cause` is carried because the desktop IPC boundary flattens this error
    /// to its `Display` alone; dropping it would leave the operator with no
    /// OS-level signal at all.
    #[error("ingest root {root} is not an ingestable directory: {cause}")]
    IngestRootMissing {
        /// The caller-supplied root, echoed so the operator sees what was read.
        root: Utf8PathBuf,
        /// OS-level cause, verbatim from `std::io::Error` where one exists.
        cause: String,
    },
    /// A FE-supplied identifier did not resolve to a known entity (404).
    ///
    /// The name is narrower than the use: `router.rs` raises it for a node id
    /// that does not parse.
    #[error("not found: {0}")]
    IngestRunNotFound(String),
    /// The core could not decide the artifact or branch an ingest left out:
    /// a detached `HEAD`, say. The message names the fix.
    #[error(transparent)]
    CheckoutArtifact(hylla_ingest::CheckoutArtifactError),
    /// A FE-supplied [`ArtifactRef`] field held only whitespace.
    ///
    /// `(artifact_id, branch)` IS the corpus key, so a blank field names a scope
    /// no ingest can ever mint while still reading as a well-formed request.
    /// [`ModelError`] admits it — `ArtifactRef::validate` guards emptiness and
    /// control bytes, which are the states a WRITE path can produce — so this
    /// boundary refuses more than the model does. `field` names the offender and
    /// never the value, which is caller-controlled.
    #[error("{field} must not be blank")]
    BlankArtifactField {
        /// Which of `artifact_id` / `branch` was blank.
        field: &'static str,
    },
    /// A declared retrieval mode cannot carry one of the request's inputs.
    ///
    /// Answering anyway would serve a question the caller did not ask, under a
    /// 200 that reads as agreement. The refused PARAM is named so the fix is the
    /// request, never a guess; the value is never echoed.
    #[error("vector mode cannot honour `{}` — {}", .refusal.param(), .refusal.why())]
    VectorModeUnsupported {
        /// Which inventoried input vector retrieval had to refuse.
        refusal: VectorRefusal,
    },
    /// A search request's `mode`, `k` and `scope` do not form a search; the
    /// text says what to change.
    #[error("search refused: {reason}")]
    SearchModeInvalid {
        /// What to change.
        reason: &'static str,
    },
    /// A declared bound was zero. A neighbour count is the caller's explicit
    /// bound, and a defaulted or clamped one is a silent cap, which is
    /// forbidden.
    #[error("{field} must be greater than zero")]
    ZeroBound {
        /// The wire path of the zero bound.
        field: &'static str,
    },
    /// Vector retrieval over an artifact whose latest ingest was
    /// structural-only. It holds no embeddings, so an empty answer would read as
    /// "nothing matches" when nothing COULD match.
    #[error(
        "`{artifact}` was ingested structural-only: it has no embeddings, so vector search cannot answer. Use keyword search, or ingest it again with embeddings."
    )]
    StructuralOnlyArtifact {
        /// The artifact@branch that was asked.
        artifact: String,
    },
    /// Vector retrieval over the whole corpus while it holds structural-only
    /// artifacts. Answering from the embedded ones alone would leave these out
    /// with no sign; the caller scopes the search instead.
    #[error(
        "vector search over the whole corpus cannot reach {}: ingested structural-only, so no embeddings. Scope the search to one artifact, use keyword search, or ingest them again with embeddings.",
        artifacts.join(", ")
    )]
    StructuralOnlyInCorpus {
        /// Every structural-only artifact@branch in the corpus.
        artifacts: Vec<String>,
    },
}

/// Mints [`VectorRefusal`]'s variants, its iterable inventory and its
/// description mapping from ONE list, so a variant that exists but is
/// undescribed is unrepresentable.
macro_rules! vector_refusals {
    ($($variant:ident($param:literal) => $why:literal),+ $(,)?) => {
        /// A request input vector retrieval cannot honour.
        ///
        /// `VectorIndex::top_k_in` takes an embedding, a `k` and a scope and
        /// nothing else, so any of these could only be DROPPED while the caller
        /// believes it was honoured — the input-was-ignored half of NO SILENT
        /// CAPS. One variant per wire param, and every refusal this leg
        /// raises lives HERE rather than bespoke at its return site: the
        /// inventory is what makes the advertised and the raised set provably
        /// the same.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum VectorRefusal {
            $(
                #[doc = $why]
                $variant,
            )+
        }

        impl VectorRefusal {
            /// Declaration-order inventory, iterable so no second hand-kept
            /// list can drift from it.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The refused wire param.
            #[must_use]
            pub const fn param(self) -> &'static str {
                match self { $(Self::$variant => $param),+ }
            }

            /// Why vector retrieval cannot honour it.
            #[must_use]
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
    Snapshot("snapshot") => "the vector index is HEAD-only; a temporal pin could only be answered from HEAD",
    After("after") => "top-k returns one unpaged result set, so a resume cursor has nothing to resume",
}

/// One row of [`crate::api::FeApi::list_artifacts`]: an artifact's identity
/// plus the storage-tracked bookkeeping about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactSummary {
    /// The artifact's identity-triple key.
    pub artifact: ArtifactRef,
    /// What storage knows about it (display name, latest ingested version).
    pub meta: ArtifactMeta,
}

/// A [`crate::api::FeApi::graph_view`] request.
///
/// WIRE STRICTNESS (CG-3b): `deny_unknown_fields` because the ConceptGroup
/// rename DELIBERATELY broke this wire. Without it, a stale
/// client's pre-rename key hits [`Self::include_concept_groups`]'s
/// `#[serde(default)]` and gets HTTP 200 with concept groups silently
/// OMITTED — measured against a live devserver, not theorised. Silent for a
/// requested `false`, silently WRONG for a requested `true`: a confident,
/// successful, incorrect answer is worse than an error. The hardcode-nothing rule forbids
/// exactly this (no silent default-coercion; enforce the declaration and
/// hard-fail surfacing the real error), so an unknown key is now a typed
/// deserialization rejection naming the offending FIELD (never its value).
///
/// Same fail-open CLASS as lagom's `Policy` and `lagom-config`'s tool map
/// KEYS; note that `deny_unknown_fields` reaches struct fields only, never
/// map keys, so it is not a general cure for that class.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphViewQuery {
    /// The scope to view (one artifact, or the corpus).
    pub scope: Scope,
    /// Explicit kind allow-list, or empty for the decl-level default (see
    /// [`passes_decl_level_filter`]).
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Whether the view draws the background kinds (package and lock file
    /// nodes) and their edges, which the default leaves out; passed to the core
    /// unchanged (see `hylla_search::analytics::left_out_by_default`). It does
    /// nothing when `kinds` is named: that list alone decides, and naming a
    /// package kind in it draws those nodes.
    #[serde(default)]
    pub include_packages: bool,
    /// Whether to populate [`GraphView::concept_groups`] — left
    /// off by default since it drains a second full scan.
    ///
    /// Wire key is exactly this field name; no serde rename bridges the
    /// pre-rename key.
    #[serde(default)]
    pub include_concept_groups: bool,
}

/// A [`crate::api::FeApi::flow_view`] request: the scope to read, and the
/// core's own [`FlowRequest`] unchanged. An unknown key is refused naming it,
/// as [`GraphViewQuery`] refuses one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowViewQuery {
    /// The scope the flow reads (one artifact, or the corpus).
    pub scope: Scope,
    /// The focus, the mode and the limits, as the core takes them.
    pub request: FlowRequest,
}

/// A [`crate::api::FeApi::graph_step`] request: the scope to read, and the
/// core's own [`StepRequest`] unchanged. An unknown key is refused naming it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphStepQuery {
    /// The scope the step reads (one artifact, or the corpus).
    pub scope: Scope,
    /// The starts, the direction, the relation and the page, as the core
    /// takes them.
    pub request: StepRequest,
}

/// A [`crate::api::FeApi::node_source`] request: one node, by its scope and
/// id. An unknown key is refused naming it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeSourceQuery {
    /// The scope the node is read in.
    pub scope: Scope,
    /// The node.
    pub id: NodeId,
}

/// How many neighbours a declared vector search retrieves: the older spelling
/// of `"mode": "vector"` with `k` beside it.
///
/// `k` is a REQUIRED plain `u32` with no serde default: a neighbour count is
/// the caller's explicit bound, and a defaulted one is a forbidden silent
/// cap. Positivity is enforced at the call against
/// [`FeError::ZeroBound`], so the wire type stays a plain integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VectorMode {
    /// Nearest-neighbour count to retrieve. Strictly positive.
    pub k: u32,
}

/// A search mode by name, as the board's search names its modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

/// A search request's `mode`: a name, or the older `{"k": n}` for vector.
///
/// Read by hand rather than as an untagged enum, so a bad value is refused
/// naming what is wrong in it (an unknown name, a missing or unknown key)
/// instead of "matches no variant".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

impl SearchMode {
    /// The mode as the core reads it.
    #[must_use]
    pub fn request(self) -> hylla_search::ModeRequest {
        match self {
            Self::Named(name) => hylla_search::ModeRequest::Named(match name {
                SearchModeName::Keyword => hylla_search::SearchModeName::Keyword,
                SearchModeName::Vector => hylla_search::SearchModeName::Vector,
                SearchModeName::Mixed => hylla_search::SearchModeName::Mixed,
            }),
            Self::Vector(VectorMode { k }) => hylla_search::ModeRequest::VectorK(k),
        }
    }
}

/// A [`crate::api::FeApi::search`] request.
///
/// A WIRE type rather than [`hylla_model::SearchQuery`] reused directly,
/// because the two carry different things: `SearchQuery` is the keyword
/// projection storage understands, while retrieval MODE is the caller's
/// declaration and never reaches storage. Reusing the storage shape is what let
/// a declared `mode` be dropped into a 200 carrying keyword hits.
///
/// `deny_unknown_fields` closes the CLASS, not one instance: any field a future
/// caller sends is refused NAMING it rather than discarded, so no one has to
/// remember to add it to a list. It reaches struct fields only, never map keys,
/// so it is not a general cure for that class.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchRequest {
    /// Free-text query string.
    pub query: String,
    /// Which indexed fields to match `query` against; empty means the storage
    /// adapter's default field set.
    #[serde(default)]
    pub fields: Vec<String>,
    /// Import-site facet filter: a dedicated reverse lookup when
    /// set, never free text.
    #[serde(default)]
    pub imports: Option<String>,
    /// Restrict to one ingested language.
    #[serde(default)]
    pub language: Option<String>,
    /// Strict structural-kind filter (exact match, e.g. `code.struct_item`) —
    /// a `WHERE`-clause exclusion, never a ranking boost.
    #[serde(default)]
    pub kind: Option<String>,
    /// Restrict to one scope, or `None` for no scope filter.
    #[serde(default)]
    pub scope: Option<Scope>,
    /// Temporal comparator over the SNAPSHOT axis; absent selects the open
    /// window.
    #[serde(default)]
    pub snapshot: Option<hylla_model::SnapshotPredicate>,
    /// Resume a previously-truncated page from this cursor.
    #[serde(default)]
    pub after: Option<hylla_model::Cursor>,
    /// Retrieval mode: `keyword`, `vector` or `mixed`, or the older
    /// `{"k": n}` for vector. Absent = keyword — never a defaulted `k`, and
    /// never a silently-chosen mode.
    #[serde(default)]
    pub mode: Option<SearchMode>,
    /// Hits a `vector` or `mixed` search returns. Required by them, refused
    /// by keyword search, which pages.
    #[serde(default)]
    pub k: Option<u32>,
}

impl SearchRequest {
    /// The first inventoried input this request carries that vector retrieval
    /// cannot honour, in [`VectorRefusal::ALL`] declaration order.
    ///
    /// Ranges over the inventory rather than a remembered list, and the
    /// per-variant match is exhaustive with no wildcard: a variant added to the
    /// macro without a mapping fails to COMPILE rather than becoming a refusal
    /// nothing raises.
    #[must_use]
    pub fn refused_vector_input(&self) -> Option<VectorRefusal> {
        VectorRefusal::ALL
            .iter()
            .copied()
            .find(|refusal| match refusal {
                VectorRefusal::Fields => !self.fields.is_empty(),
                VectorRefusal::Imports => self.imports.is_some(),
                VectorRefusal::Language => self.language.is_some(),
                VectorRefusal::Kind => self.kind.is_some(),
                VectorRefusal::Snapshot => self.snapshot.is_some(),
                VectorRefusal::After => self.after.is_some(),
            })
    }

    /// The keyword projection storage understands. Consumes the request, so the
    /// declared `mode` cannot be silently left behind on a surviving copy.
    #[must_use]
    pub fn into_keyword_query(self) -> hylla_model::SearchQuery {
        hylla_model::SearchQuery {
            query: self.query,
            fields: self.fields.into_iter().map(Into::into).collect(),
            imports: self.imports.map(Into::into),
            language: self.language.map(Into::into),
            kind: self.kind.map(Into::into),
            scope: self.scope,
            snapshot: self.snapshot,
            after: self.after,
            page_rows: None,
        }
    }
}

/// A [`crate::api::FeApi::search`] answer: one page of hits, and the mark when
/// its meaning search could not run. The page is flattened, so the wire keeps
/// `items`, `next_cursor` and `truncated` at the top level. A mixed search's
/// hits each carry `reasons`: which half found it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchAnswer {
    /// The hits.
    #[serde(flatten)]
    pub page: hylla_model::Page<hylla_search::RankedHit>,
    /// True when the approximate vector index answered, even if it found no hits.
    pub approximate: bool,
    /// Set when vector or mixed mode could not run its meaning search: the
    /// hits are then keyword hits, and this says why. Omitted otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limited: Option<hylla_search::Limited>,
}

impl From<hylla_search::MixedPage> for SearchAnswer {
    fn from(answer: hylla_search::MixedPage) -> Self {
        Self {
            page: answer.page,
            approximate: answer.approximate,
            limited: answer.limited,
        }
    }
}

impl SearchAnswer {
    /// A successful vector read retains its index mode even on an empty page.
    pub(crate) fn from_meaning(
        answer: hylla_search::MeaningAnswer,
        mode: hylla_model::VectorSearchMode,
    ) -> Self {
        let approximate = answer.limited.is_none() && mode.is_approximate();
        Self::of(answer.page, answer.limited, approximate)
    }

    /// An answer of single-mode hits.
    #[must_use]
    pub fn of(
        page: hylla_model::Page<hylla_model::SearchHit>,
        limited: Option<hylla_search::Limited>,
        approximate: bool,
    ) -> Self {
        Self {
            approximate,
            page: hylla_model::Page {
                items: page.items.into_iter().map(Into::into).collect(),
                next_cursor: page.next_cursor,
                truncated: page.truncated,
            },
            limited,
        }
    }
}

/// A [`crate::api::FeApi::node_detail`] result: one node plus its full
/// incoming/outgoing edge set (both drained to completion, no silent cap).
#[derive(Debug, Clone, Serialize)]
pub struct NodeDetail {
    /// The requested node.
    pub node: Node,
    /// Every edge with `to == node.core.id`.
    pub incoming: Vec<Edge>,
    /// Every edge with `from == node.core.id`.
    pub outgoing: Vec<Edge>,
}

/// A [`crate::api::FeApi::ingest_start`] request.
#[derive(Debug, Clone, Deserialize)]
pub struct IngestRequest {
    /// Filesystem path to the repo root to walk (see
    /// `crate::api::run_code_ingest`'s doc for the code-only-route
    /// limitation this covers).
    pub repo: Utf8PathBuf,
    /// The artifact id to ingest this repo state under; left out, the core
    /// reads it from the checkout's git origin, and refuses a folder with no
    /// git origin. The branch is always the one the checkout
    /// has checked out: [`hylla_ingest::checkout_artifact()`]. `null` reads as
    /// left out.
    #[serde(default, deserialize_with = "null_as_default")]
    pub artifact: IngestArtifact,
    /// Caller-supplied RELEASE identity for this ingest as a bare
    /// `major.minor.patch` semver STRING (matching the CLI's `--release-version`
    /// UX), turned into the decimal release number by the shared
    /// [`hylla_model::release::Version::parse_semver`] and recorded write-once in the snapshot↔version mapping (NOT the snapshot
    /// axis). The snapshot itself is auto-derived by ingest-count (next committed
    /// band), so this value never determines where graph rows land.
    /// Taking the semver STRING — rather than a raw `i64` — keeps the recorded
    /// encoding IDENTICAL to a CLI / MCP ingest (one encoding per
    /// `snapshot_versions.version` column; else the V4 range resolver mis-orders).
    pub version: String,
    /// What this artifact IS (`code`, `docs`, …). Required: every kind the walk
    /// finds must be one it covers.
    pub artifact_type: String,
    /// The prompt set the artifact is summarized under, declared to serve
    /// `artifact_type`. Required: the app shows it pre-filled, never fills it
    /// in behind the user.
    pub prompt_profile: String,
    /// Gitignore-style patterns to leave out of THIS ingest. Not saved.
    #[serde(default)]
    pub ignore: Vec<String>,
}

/// A value whose `null` reads as its default, as a missing key does.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// The artifact an [`IngestRequest`] names: only its id. The branch is the
/// one the checkout has checked out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IngestArtifact {
    /// The artifact id, or `None` for the repository's id.
    #[serde(default)]
    pub artifact_id: Option<String>,
    /// The `branch` an older client still sends. It never names the branch:
    /// [`hylla_ingest::artifact_for_ingest()`] ignores it when it is the
    /// checkout's and refuses the ingest when it is not.
    #[serde(default, rename = "branch")]
    pub sent_branch: Option<String>,
}

/// Names `artifact`'s id and sends no branch: the core reads the branch from
/// the checkout.
impl From<ArtifactRef> for IngestArtifact {
    fn from(artifact: ArtifactRef) -> Self {
        Self {
            artifact_id: Some(artifact.artifact_id.to_string()),
            sent_branch: None,
        }
    }
}

/// One artifact type the app offers, with the user's saved prompt set for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArtifactTypeChoice {
    /// The type's name.
    pub name: String,
    /// What it is for.
    pub description: String,
    /// The languages and formats it covers.
    pub covers: Vec<String>,
    /// The prompt set the user saved for it, which the field is pre-filled
    /// from.
    pub default_prompt_set: Option<String>,
}

/// One prompt set the app offers, with the types it serves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PromptSetChoice {
    /// The set's name.
    pub name: String,
    /// What it is for, when described.
    pub description: Option<String>,
    /// Every type it serves.
    pub serves: Vec<String>,
}

/// What an ingest may declare: every type and every prompt set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IngestChoices {
    /// Every declared type, ascending.
    pub artifact_types: Vec<ArtifactTypeChoice>,
    /// Every prompt set, ascending.
    pub prompt_sets: Vec<PromptSetChoice>,
    /// How long the app waits for one ingest to answer, ms — the declared
    /// `ingest.wait`. An ingest outlasts a read's deadline, so it gets its own.
    pub wait_timeout_ms: u64,
}

/// Saves (or clears) the user's prompt set for one type.
#[derive(Debug, Clone, Deserialize)]
pub struct IngestTypeDefaultRequest {
    /// The type.
    pub artifact_type: String,
    /// The prompt set; `None` clears the choice.
    pub prompt_set: Option<String>,
}

/// Counts from one completed ingest run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IngestSummary {
    /// The artifact and branch this ingest stored under, as named or as the
    /// core decided them.
    pub artifact: ArtifactRef,
    /// Every file the walk surfaced (before route/skip filtering).
    pub files_walked: u64,
    /// Files successfully parsed and built into graph content.
    pub files_ingested: u64,
    /// Walked files not built. Zero from any current ingest: a file that
    /// cannot be built refuses the ingest instead.
    pub files_skipped: u64,
    /// Nodes written by the batch `apply`.
    pub nodes_written: u64,
    /// Edges written by the batch `apply`.
    pub edges_written: u64,
    /// Snapshot windows closed by the batch `apply` (re-ingest churn).
    pub windows_closed: u64,
    /// Vector-less receipt: atomic content-embedding writes for this
    /// run, taken verbatim from `IngestReport::embedding.embedded()`.
    ///
    /// THREE-state, and the `None` collapse is DELIBERATE — `embedded()` maps
    /// BOTH `Vectorless` and `Unknown` to `None`, so splitting them here would
    /// invent a distinction the source does not carry and change this wire:
    /// - `None` — no configured embedding pass.
    /// - `Some(0)` — a configured pass over ZERO eligible content. A PASS, not
    ///   a failure: contentless / zero-eligible ingests legitimately write no
    ///   rows; the invariant is ELIGIBLE content, never a raw row count.
    /// - `Some(n > 0)` — `n` eligible content nodes embedded.
    pub embedded: Option<u64>,
    /// Languages this ingest walked whose nodes carry NO cross-file edges: no
    /// language server served them, and nothing guessed one. Empty means every
    /// walked code language was served.
    ///
    /// On the wire because a missing edge is invisible in the rendered graph —
    /// a viewer who cannot see the gap reads a partial dependency picture as a
    /// complete one.
    pub unserved_languages: Vec<UnservedLanguage>,
    /// Language servers this ingest queried that declare no ready signal. If
    /// one answered while still loading, edges of its language are missing —
    /// and a missing edge is invisible in the rendered graph. Empty means
    /// every queried server declared a signal.
    pub servers_without_ready_signal: Vec<ServerWithoutReadySignal>,
    /// Imported uses without a complete answer, including the first missing reason.
    pub unresolved_imports: Vec<hylla_ingest::lsp::imports::UnresolvedImport>,
    /// Every declaration with missing calls, including unanswered lookups.
    pub call_hierarchy_gaps: Vec<hylla_ingest::CallHierarchyGap>,
    /// The ignore patterns this call declared.
    pub ignore_patterns: Vec<String>,
    /// Files those patterns left out; not counted in `files_walked`.
    pub files_ignored_by_call: u64,
    /// Files Hylla itself left out before routing, each named; not counted
    /// in `files_walked`. The skip list's drops are here, under `skip_list`.
    pub not_read: hylla_ingest::NotRead,
    /// The skip list applied, each list with the layer that set it. The files
    /// it kept out are in `not_read`.
    pub skip_list: hylla_ingest::skiplist::SkipListReport,
    /// Markdown links that wrote no `links-to` edge, counted by reason, and
    /// links whose heading was not found.
    pub doc_links: hylla_ingest::DocLinkReport,
    /// The plain-text split this ingest took: every text file Hylla has no
    /// parser for, named, with the warning that the result is weaker. `None`
    /// when no file went that way.
    pub plain_text: Option<hylla_ingest::PlainTextReport>,
    /// One entry per lock file a reader exists for: its graph's counts, or
    /// why it was not read. A lock not read keeps its node, but none of its
    /// packages is in the graph, and the rendered graph cannot show that.
    pub lockfile_dependencies: Vec<hylla_ingest::surfaces::lockfile::LockfileDependencyReport>,
}

/// One walked code language no language server served, and how many files of it
/// the walk yielded — the serde projection of `hylla_ingest::UnservedLanguage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnservedLanguage {
    /// Parser language name, lowercase.
    pub language: String,
    /// Files of this language the walk yielded.
    pub files: u64,
}

/// One queried language server that declares no ready signal — the serde
/// projection of `hylla_ingest::ServerWithoutReadySignal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerWithoutReadySignal {
    /// Parser language name, lowercase.
    pub language: String,
    /// Server executable, as declared.
    pub command: String,
}

/// Enrichment (bottom-up summary) coverage for one artifact.
///
/// A simplified projection: `total_nodes`/`summarized_nodes` count every
/// node in the artifact's scope and how many carry
/// `hylla_model::Node::enrichment.is_some()`, rather than first narrowing to
/// only the nodes `hylla_enrich`'s eligibility policy would classify as
/// summary targets — the FE coverage view wants "how much of this graph is
/// summarized" at a glance, not the eligibility-policy-filtered subset a
/// deeper enrichment-ops view would need.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct EnrichmentCoverage {
    /// Every node in the artifact's scope.
    pub total_nodes: u64,
    /// Nodes with `enrichment.is_some()`.
    pub summarized_nodes: u64,
    /// `summarized_nodes / total_nodes`, or `0.0` for an empty scope
    /// (never a division-by-zero panic).
    pub coverage_ratio: f32,
}

/// Parses a raw FE-supplied string into a [`NodeId`].
///
/// `NodeId` is a single-field tuple struct, so serde treats it as a
/// "newtype" and deserializes transparently from the inner `SmolStr`'s own
/// representation (a JSON string) — this is the one supported construction
/// path for FE input, since `hylla_model` deliberately exposes no public
/// `NodeId::new` (production code always composes ids via
/// `NodeIdBuilder`, never parses a caller-supplied string as a peer
/// construction route).
///
/// # Errors
/// Never actually fails for a plain string input — `serde_json`'s
/// `Value::String -> NodeId` newtype path has no fallible step — but keeps
/// a `Result` so a future non-string-shaped id representation cannot become
/// a silent panic.
pub fn parse_node_id(raw: &str) -> Result<NodeId, serde_json::Error> {
    serde_json::from_value(serde_json::Value::String(raw.to_owned()))
}

/// One workflow-event row on the FE wire — the serde-pure projection of
/// `hylla_settings::EventRow` (which carries NO serde derives, event_log.rs:30,
/// and whose crate this contract crate must NOT depend on in `lib`). The
/// `EventRow`→`WorkflowEvent` conversion lives ONLY in the devserver bin /
/// src-tauri command shim (both already dep `hylla-settings`); keeping this
/// shape adapter-free is what lets `cargo check -p hylla-fe-api` (no features)
/// link no settings crate.
///
/// `id` is the monotonic UUIDv7 subscription cursor (event_log.rs:32): FE
/// replays the whole log with `after="0"` then polls with the last-seen `id`.
/// `payload` is a first-class JSON value (NOT a re-encoded string) so it
/// round-trips byte-exact through the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowEvent {
    /// Monotonic UUIDv7 string — subscription cursor AND primary key.
    pub id: String,
    /// Emission wall-clock (Unix milliseconds).
    pub ts_ms: i64,
    /// Coarse event scope wire token (opaque here; `hylla-workflow` owns it).
    pub scope: String,
    /// Owning run id, if any (`None` for pre-run/annotation events).
    pub run_id: Option<String>,
    /// Owning workflow id, if any.
    pub workflow: Option<String>,
    /// `/`-joined step instance path, if the event targets a step.
    pub step_key: Option<String>,
    /// Snake_case event name (closed taxonomy in `hylla-workflow`).
    pub name: String,
    /// Per-event JSON payload — a real JSON value, never a double-encoded
    /// string.
    pub payload: serde_json::Value,
    /// Id of the event that caused this one; `None` for an event nothing caused.
    /// The durable join is what answers "why did this run", which ordering cannot.
    pub caused_by: Option<String>,
}

/// The kanban board: a projection of the work graph, with columns taken from
/// the declared vocabulary in declared order.
///
/// A card whose column is not in `columns` is still listed, never dropped: the
/// viewer must surface the mismatch loudly.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanBoard {
    /// Declared columns, ascending by declared position.
    pub columns: Vec<KanbanColumn>,
    /// Every run node at HEAD, ordered by run id.
    pub runs: Vec<KanbanRun>,
    /// Every card at HEAD that is a step of a run, ordered by run id then step key.
    pub cards: Vec<KanbanCard>,
    /// Every card at HEAD tied to no run, ordered by id.
    pub free_cards: Vec<KanbanFreeCard>,
    /// Who this host writes the person's cards, comments and answers as;
    /// `None` on a host that writes nothing as anyone.
    #[serde(default)]
    pub person: Option<String>,
    /// Who a new card, comment or answer is addressed to unless the person
    /// picks otherwise, as `board.recipients` declares; empty when nothing is
    /// declared, so the person picks every recipient.
    #[serde(default)]
    pub recipients_default: Vec<String>,
    /// Everyone the person may pick on any card, each by the one name it
    /// currently goes by: each session whose lock is held now or cannot be
    /// read, the person, and each declared default not proven ended, as
    /// [`hylla_work::NamesOffered::offered`]. A card's writer is pickable
    /// only when this list holds it.
    #[serde(default)]
    pub participants: Vec<String>,
    /// The sessions connected within the declared `board.sessions` window,
    /// each by its bound name: the ones the person may remove from the
    /// board. A session here is not always offered in
    /// [`Self::participants`].
    #[serde(default)]
    pub sessions: Vec<String>,
    /// Older names, each mapped to the current name it means: shown as that
    /// name, and an item addressed to it reaches that session.
    #[serde(default)]
    pub aliases: std::collections::BTreeMap<String, String>,
    /// Cards off the board, the most recently archived first: the Archived
    /// lane, last on the board, each with Restore. Empty while the lane is
    /// hidden, so a board's whole history never rides every read; the lane's
    /// size is `archived_count` either way.
    #[serde(default)]
    pub archived_cards: Vec<KanbanFreeCard>,
    /// How many cards the Archived lane holds, whether or not it is shown, so
    /// a hidden lane still says what it hides.
    #[serde(default)]
    pub archived_count: usize,
    /// Whether the person shows the Archived lane; it ships hidden.
    #[serde(default)]
    pub archived_lane_shown: bool,
    /// Whether sub-cards show as their own cards, each with a chip naming its
    /// parent, rather than inside their parent; it ships off.
    #[serde(default)]
    pub sub_cards_separate: bool,
    /// The kinds a card may be, each with its colour.
    #[serde(default)]
    pub card_kinds: Vec<KanbanTag>,
    /// The labels a thread entry may carry, each with its colour.
    #[serde(default)]
    pub entry_labels: Vec<KanbanTag>,
    /// The colours the board offers, by the names the theme draws.
    #[serde(default)]
    pub colours: Vec<String>,
}

/// One declared card kind or entry label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanTag {
    /// The id a card or entry stores.
    pub name: String,
    /// The words to show; `None` shows the name.
    pub label: Option<String>,
    /// One of the board's colours; `None` for none.
    pub colour: Option<String>,
}

/// How far one item has got with one of its recipients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanReceipt {
    /// The recipient.
    pub to: String,
    /// `delivered`: handed to the recipient's session. `received`: the
    /// recipient said it read it. `pushed`: a push about it reached the
    /// recipient's phone.
    pub stage: String,
    /// When, RFC 3339 in UTC.
    pub at: String,
}

/// One card tied to no run, at its current column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanFreeCard {
    /// Work-graph node id.
    pub id: String,
    /// Short title.
    pub title: String,
    /// The column the card's open window records.
    pub column: String,
    /// The branch its work happens on, once linked.
    pub branch: Option<String>,
    /// Free text.
    pub body: String,
    /// Files attached to the card itself, in the order they were added.
    #[serde(default)]
    pub attachments: Vec<KanbanAttachment>,
    /// The card version this read saw; a new one on every change to the card.
    pub version: String,
    /// Who created the card.
    pub author: String,
    /// The `work.db` write that created the card, counted from the first. It
    /// orders cards by age and is not a clock time: `work.db` records none.
    pub created_seq: i64,
    /// The `work.db` write that put the card on top: its creation, or the
    /// latest escalation on it. "Newest first" orders by it.
    pub topped_seq: i64,
    /// The latest `work.db` write to the card or to its thread: an edit, a
    /// move, a comment, a question, an answer or an outcome. Files attached
    /// later do not count.
    pub updated_seq: i64,
    /// Comments on the card, in the order they were added. A line the board
    /// wrote to record a change to the card is in [`Self::history`], never
    /// here.
    pub comments: Vec<KanbanEntry>,
    /// The card's history: each line the board wrote to record a move, pin,
    /// style, archive, restore, edit, re-parent or recipients change, oldest
    /// first, each of kind `board_change`. Absent on the wire when empty.
    /// When [`Self::thread_held`] is `false` it holds only each line that adds
    /// a recipient, its `body` empty and its `change` naming who was added:
    /// such a line can be the only trace that the card now goes to someone,
    /// so the board must see it to show the card as new to them. No count or
    /// mark reads any other history line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<KanbanEntry>,
    /// Every question on the card, answered or open, in the order they were added.
    pub questions: Vec<KanbanQuestion>,
    /// Outcomes recorded on the card, in the order they were added.
    pub outcomes: Vec<KanbanEntry>,
    /// Everyone who has written on the card, its maker first, each once, in
    /// the order they first wrote: who "Respond all" addresses.
    #[serde(default)]
    pub writers: Vec<String>,
    /// Who the card was sent to when it was made; empty when it named no one.
    #[serde(default)]
    pub to: Vec<String>,
    /// When the card was made, RFC 3339 in UTC; `None` when not kept.
    #[serde(default)]
    pub sent_at: Option<String>,
    /// How far the card has got with each recipient, in the order recorded.
    #[serde(default)]
    pub receipts: Vec<KanbanReceipt>,
    /// Pinned to the top of its column in every sort.
    #[serde(default)]
    pub pinned: bool,
    /// Its declared kind; `None` for none.
    #[serde(default)]
    pub kind: Option<String>,
    /// Its colour; `None` for none.
    #[serde(default)]
    pub colour: Option<String>,
    /// Its place in its column's "Your order", counted from 0; `None` for an
    /// archived card.
    #[serde(default)]
    pub position: Option<usize>,
    /// Off the board, in the Archived lane.
    #[serde(default)]
    pub archived: bool,
    /// The latest `work.db` write to anything this card shows, files and
    /// receipts included: a reader holding the card as of a write has missed
    /// a change to it exactly when this is later.
    #[serde(default)]
    pub touched_seq: i64,
    /// `false` when this read left the texts of the thread out: every entry
    /// keeps its id, kind, author, files and receipts, and its body is empty
    /// until the card is read whole. A reader opening the card reads it whole.
    #[serde(default = "thread_held")]
    pub thread_held: bool,
    /// What the card's own text links to, as [`KanbanEntry::links`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<KanbanLink>,
    /// The node id of the card this one is under; `None` for a card under no
    /// other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// A card read without saying otherwise carries its whole thread.
const fn thread_held() -> bool {
    true
}

/// A file on the desktop a card or its thread points at. A reference, never a
/// copy: its bytes are read by `attachment_id` alone, and only while they still
/// hash to `sha256`.
///
/// It names the folder the file is in, which the card shows as where it was
/// saved, and never the file's own path: the file is read by id alone, on the
/// desktop and on the phone alike.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanAttachment {
    /// Work-graph node id of the attachment.
    pub attachment_id: String,
    /// The file's name, its last path segment, for a label.
    pub file_name: String,
    /// Size in bytes when attached.
    pub size: u64,
    /// Lowercase hex SHA-256 when attached.
    pub sha256: String,
    /// Media type, e.g. `image/png`.
    pub media_type: String,
    /// Who attached it.
    pub author: String,
    /// When it was attached, RFC 3339 in UTC; `None` for a file attached
    /// before the time was kept.
    #[serde(default)]
    pub added_at: Option<String>,
    /// The folder on the desktop the file is in: where it was saved.
    #[serde(default)]
    pub folder: String,
    /// The file this one is a marked copy of, shown as "marked copy of …";
    /// `None` for a file that is not a copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_of: Option<KanbanCopyOf>,
    /// What a link pinned the file to: the commit it is read from, or its
    /// bytes when no commit held it. `None` for a file attached without a
    /// link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<KanbanAttachmentPin>,
}

/// What a linked file is pinned to, so a reader sees the exact bytes the
/// link shows. The MCP attachment serves the same shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KanbanAttachmentPin {
    /// Read from this commit of its repository, never from disk.
    Commit {
        /// The commit `HEAD` was at when the link was made, 40 hex digits.
        commit: String,
        /// The branch the link was made on.
        branch: String,
    },
    /// No commit held the file, so its bytes as attached are what the link
    /// shows.
    Content,
}

/// The file a marked copy was made from: always a file on the same card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanCopyOf {
    /// Work-graph node id of the original attachment.
    pub attachment_id: String,
    /// The original's name, for "marked copy of …".
    pub file_name: String,
}

/// One declared board column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanColumn {
    /// Column name as declared: the id a card's `column` holds.
    pub name: String,
    /// The declared words to show for it; `None` when none are declared.
    pub label: Option<String>,
    /// Declared display position.
    pub position: i64,
    /// The person hid it; the board shows it again on Show.
    #[serde(default)]
    pub hidden: bool,
    /// Its cards are the person's alone: no agent reads them, and nothing in
    /// it reaches anyone until the person sends it.
    #[serde(default)]
    pub private: bool,
    /// One of the board's colours; `None` for none.
    #[serde(default)]
    pub colour: Option<String>,
    /// Its cards' ids in "Your order", top first: pinned cards, the latest
    /// activity first; then every card with activity since the person last
    /// ordered the column, the latest first; then the cards in the order the
    /// person put them. Empty for a column holding no card.
    #[serde(default)]
    pub order: Vec<String>,
}

/// One run node of the work graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanRun {
    /// Work-graph node id.
    pub id: String,
    /// The workflow run id the event log carries.
    pub run_id: String,
    /// Owning workflow id; empty when the run's first event named none.
    pub workflow: String,
}

/// One card of the work graph at its current column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanCard {
    /// Work-graph node id.
    pub id: String,
    /// The run this card is a step of.
    pub run_id: String,
    /// The step key the event log carries.
    pub step_key: String,
    /// The column the card's open window records.
    pub column: String,
    /// Files attached to the card itself, in the order they were added.
    #[serde(default)]
    pub attachments: Vec<KanbanAttachment>,
    /// Who created the card.
    pub author: String,
    /// As [`KanbanFreeCard::created_seq`].
    pub created_seq: i64,
    /// As [`KanbanFreeCard::topped_seq`].
    pub topped_seq: i64,
    /// As [`KanbanFreeCard::updated_seq`].
    pub updated_seq: i64,
    /// As [`KanbanFreeCard::comments`].
    pub comments: Vec<KanbanEntry>,
    /// As [`KanbanFreeCard::history`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<KanbanEntry>,
    /// Every question on the card, answered or open, in the order they were added.
    pub questions: Vec<KanbanQuestion>,
    /// Outcomes recorded on the card, in the order they were added.
    pub outcomes: Vec<KanbanEntry>,
    /// As [`KanbanFreeCard::writers`].
    #[serde(default)]
    pub writers: Vec<String>,
    /// As [`KanbanFreeCard::position`].
    #[serde(default)]
    pub position: Option<usize>,
    /// As [`KanbanFreeCard::touched_seq`].
    #[serde(default)]
    pub touched_seq: i64,
    /// As [`KanbanFreeCard::thread_held`].
    #[serde(default = "thread_held")]
    pub thread_held: bool,
}

/// One comment, outcome or answer of the work graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanEntry {
    /// Work-graph node id.
    pub id: String,
    /// What it is: `comment`, `escalation`, `board_change`, `outcome` or
    /// `answer`.
    #[serde(default)]
    pub kind: String,
    /// Its declared label; `None` for none.
    #[serde(default)]
    pub label: Option<String>,
    /// Whether it notifies whoever `to` names; `None` on an entry written
    /// before entries said so.
    #[serde(default)]
    pub notify: Option<bool>,
    /// The board change a `board_change` line records: `action` (moved,
    /// reordered, pinned, unpinned, archived, restored, edited, styled,
    /// reparented, recipients) and its details.
    #[serde(default)]
    pub change: Option<serde_json::Value>,
    /// Who wrote it.
    pub author: String,
    /// Its text.
    pub body: String,
    /// Files attached to it, in the order they were added.
    #[serde(default)]
    pub attachments: Vec<KanbanAttachment>,
    /// Who it was sent to; empty on an outcome and on anything that named no
    /// one, which is never sent.
    #[serde(default)]
    pub to: Vec<String>,
    /// When it was written, RFC 3339 in UTC; `None` on an outcome and on
    /// anything written before the time was kept.
    #[serde(default)]
    pub sent_at: Option<String>,
    /// How far it has got with each recipient, in the order recorded.
    #[serde(default)]
    pub receipts: Vec<KanbanReceipt>,
    /// On the answer to a settings request, the person's decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_decision: Option<KanbanSettingsDecision>,
    /// What its text links to, by key. The keys must match the references in the text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<KanbanLink>,
}

/// A settings change an agent asks the person to approve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanSettingsRequest {
    /// Why, in the agent's words; `None` when it gave none.
    #[serde(default)]
    pub reason: Option<String>,
    /// The settings tools the agent called, in order.
    pub tools: Vec<String>,
    /// Every setting the request changes, from and to.
    pub changes: Vec<KanbanSettingChange>,
}

/// One setting a request changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanSettingChange {
    /// Which setting.
    pub setting: String,
    /// Which part of it.
    pub field: String,
    /// What it is now; `None` where it is not set yet.
    pub from: Option<String>,
    /// What it becomes; `None` where it is removed.
    pub to: Option<String>,
    /// The same change as the person reads it, in the Settings window's own
    /// words, so every screen names a setting one way.
    pub words: KanbanSettingWords,
    /// Only on an open request whose setting changed after it was asked:
    /// what it held when asked. `from` and `words.from` then say what it
    /// holds now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_from: Option<KanbanAskedFrom>,
}

/// What a setting held when a request was made, once it has changed since.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanAskedFrom {
    /// As stored; `None` where it was not set.
    #[serde(default)]
    pub from: Option<String>,
    /// As the person reads it; `None` where it was not set.
    #[serde(default)]
    pub words: Option<String>,
}

/// One change as the person reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanSettingWords {
    /// The setting's name.
    pub name: String,
    /// Where it is in Settings, e.g. "Settings › Board"; `None` if nowhere.
    #[serde(default)]
    pub place: Option<String>,
    /// What it reads now; `None` where it is not set.
    #[serde(default)]
    pub from: Option<String>,
    /// What it will read; `None` where it is removed.
    #[serde(default)]
    pub to: Option<String>,
}

/// The person's decision on a settings request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanSettingsDecision {
    /// `true` for approved.
    pub approved: bool,
    /// What the person said.
    #[serde(default)]
    pub comment: Option<String>,
    /// How many stored rows the approval wrote; 0 for a denial.
    pub changed: usize,
}

/// One question on a card with the answers that settle it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanQuestion {
    /// A scoped read failure; absent only when the question was read successfully.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Work-graph node id, as [`CardAnswerRequest::question_id`] takes it.
    pub id: String,
    /// Who asked.
    pub author: String,
    /// One-line title; `None` for a question written without one.
    pub title: Option<String>,
    /// The question.
    pub body: String,
    /// Its declared label; `None` for none.
    #[serde(default)]
    pub label: Option<String>,
    /// Whether it notifies whoever it is for; `None` on a question written
    /// before entries said so.
    #[serde(default)]
    pub notify: Option<bool>,
    /// Id of the question this one follows up, when it is a follow-up.
    pub caused_by: Option<String>,
    /// `true` for the question the card raised about itself; `false` for one
    /// asked on purpose. From the stored cause edge, never the title or the id.
    pub raised_by_card: bool,
    /// Answers, in the order they were added; empty while the question is open.
    pub answers: Vec<KanbanEntry>,
    /// Files attached to the question, in the order they were added.
    #[serde(default)]
    pub attachments: Vec<KanbanAttachment>,
    /// As [`KanbanEntry::to`].
    #[serde(default)]
    pub to: Vec<String>,
    /// As [`KanbanEntry::sent_at`].
    #[serde(default)]
    pub sent_at: Option<String>,
    /// As [`KanbanEntry::receipts`].
    #[serde(default)]
    pub receipts: Vec<KanbanReceipt>,
    /// The settings change this question asks the person to approve; `None`
    /// on every other question. Such a question is answered only by
    /// [`CardAnswerRequest::decision`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_request: Option<KanbanSettingsRequest>,
    /// As [`KanbanEntry::links`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<KanbanLink>,
}

/// The person's Approve or Deny on a settings request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardDecision {
    /// Every change applies, in one write.
    Approve,
    /// Nothing applies; the answer's text goes back to the agent.
    Deny,
}

/// The developer's answer to one question on one card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardAnswerRequest {
    /// Work-graph node id of the card, as [`KanbanCard::id`].
    pub card_id: String,
    /// Work-graph node id of the question on that card.
    pub question_id: String,
    /// The answer; on a run's card it is also the value the waiting gate resumes with.
    pub text: String,
    /// Who the answer goes to, by name, as the person picked them; an empty
    /// pick is refused. Absent, it goes where the reply box sends an answer
    /// left untouched: whoever asked, then the declared default recipients.
    /// An app installed before recipients existed sends none, and a desktop
    /// update must not stop it answering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec<String>>,
    /// Absolute paths of files on the desktop to attach to the answer, each
    /// checked before the answer is written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    /// The decision on a settings request, which takes no other answer;
    /// `text` is then what the person said, and may be blank. `None` on
    /// every other question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<CardDecision>,
    /// What the answer's text links to; see [`LinkRequest`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRequest>,
}

impl CardAnswerRequest {
    /// Every desktop path the answer would attach: its files and each file
    /// it links.
    #[must_use]
    pub fn sent_paths(&self) -> Vec<String> {
        let mut paths = self.attachments.clone();
        paths.extend(linked_paths(&self.links));
        paths
    }
}

/// What an accepted answer wrote and how the resumed run ended. The run fields are all `None` for
/// an answer on a board card, which resumes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardAnswerOutcome {
    /// Work-graph node id of the answer.
    pub answer_id: String,
    /// The run the answer resumed.
    pub run_id: Option<String>,
    /// The gated step the answer settled.
    pub step_key: Option<String>,
    /// The resumed run's disposition: `completed`, `failed`, `cancelled` or `suspended`.
    pub run_status: Option<String>,
    /// Why what the answer released was not pushed to the agents it held. The
    /// answer stands, and each of them is handed its work by its next event. A
    /// settings decision is pushed after its reply, so on one this says what an
    /// earlier decision's push did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_push_failed: Option<String>,
    /// Present when the asker is not running now and gets the answer when a
    /// session takes the name, when a default recipient was left out because
    /// it is not running now, or when who runs under its names could not be
    /// checked. The answer is stored either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_held: Option<NotHeld>,
}

/// The developer deletes one board card with its thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardDeleteRequest {
    /// Work-graph node id of the card, as [`KanbanFreeCard::id`].
    pub card_id: String,
    /// The card version the person was shown, as [`KanbanFreeCard::version`].
    /// A card changed since — moved, retitled, archived — is refused.
    pub card_version: String,
    /// Every thread node id the person was shown: questions, their answers,
    /// comments and outcomes. A thread that has changed since is refused, so
    /// nothing is deleted unseen.
    pub thread: Vec<String>,
}

/// What a board reader polls instead of the board. Two marks that differ mean
/// the board may read differently; two that match mean it reads the same.
/// Opaque: a reader compares it and never takes it apart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanBoardMark {
    /// The latest `work.db` write and the declared columns, as one token.
    pub mark: String,
}

/// One card as the board shows it. At most one half is set; both are empty
/// when the card is deleted or was never made. An archived card is set,
/// flagged `archived`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanCardRead {
    /// The card, when it is a run's step.
    pub card: Option<KanbanCard>,
    /// The card, when it is tied to no run.
    pub free_card: Option<KanbanFreeCard>,
    /// The card's duties, as the person may see them; empty when it has none.
    /// Absent when no duty was read: a card that is not there, or a read that
    /// does not read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duties: Option<Vec<KanbanCardDuty>>,
    /// How many of the card's duty rows could not be read and are left out of
    /// `duties`. Absent when every one was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duties_unreadable: Option<usize>,
}

/// One duty on a card, as the app reads it. Its blockers and their count are
/// the ones the queue's row for the same duty shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanCardDuty {
    /// Which duty, where one card holds several; absent for the card's one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duty: Option<String>,
    /// Who answers for it, by current name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Who holds it and does the work, by current name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// Its state, one the board's queue declares.
    pub state: String,
    /// What it waits on, by node id, that the person may be told of.
    pub blocked_by: Vec<String>,
    /// How many more it waits on that the person may not be told of.
    pub blocked_out_of_sight: usize,
    /// That an agent it named as owner or assignee has ended, and who was
    /// told. Absent when none has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder_ended: Option<KanbanHolderEnded>,
}

/// That an agent a duty named has ended, as stored on the duty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanHolderEnded {
    /// The ended agent's board name, as current when the duty was marked.
    pub name: String,
    /// The token of that one ending, such as the agent's short id.
    pub ending: String,
    /// Who was told; empty when no notice could be written.
    pub told: Vec<String>,
    /// Whether nobody held the queue, so the work has no one to answer for it.
    pub orphaned: bool,
    /// When it was marked, RFC 3339.
    pub at: String,
}

/// One card and the cards around it, as the person sees them now: the read
/// the board's flow view draws. The core read decides what is in it and what
/// is left out; this carries it as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanCardGraph {
    /// The focus first, then the cards around it: its parent, its sub-cards,
    /// the cards it links, the cards that link it and the cards it waits on.
    pub cards: Vec<KanbanGraphCard>,
    /// The edges between those cards, by kind, then `from`, then `to`.
    pub edges: Vec<KanbanCardEdge>,
    /// Whether the cards that wait on the focus were read.
    pub waits_on_focus: KanbanWaitsOnFocus,
    /// What the read left out.
    pub left_out: KanbanCardGraphLeftOut,
}

/// Every card of the board the person sees now, and the edges between them:
/// the read the board's whole flow view draws. The core read decides what is
/// in it and what is left out; this carries it as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanBoardGraph {
    /// The cards shown, in id order.
    pub cards: Vec<KanbanGraphCard>,
    /// The edges between those cards, by kind, then `from`, then `to`. No
    /// edge names an entry.
    pub edges: Vec<KanbanCardEdge>,
    /// What the read left out. `not_shown` is always zero: a card the person
    /// may not see is never counted.
    pub left_out: KanbanCardGraphLeftOut,
}

/// One card of a [`KanbanCardGraph`] or a [`KanbanBoardGraph`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanGraphCard {
    /// Work-graph node id of the card, as [`KanbanCard::id`].
    pub id: String,
    /// The card's key.
    pub key: String,
    /// The card's title.
    pub title: Option<String>,
    /// The column it sits in.
    pub column: Option<String>,
    /// Whether it is archived.
    pub archived: bool,
}

/// What an edge between two cards means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KanbanCardEdgeKind {
    /// `from` is a sub-card of `to`.
    Parent,
    /// `from`'s text, or an entry on it, links `to`.
    Link,
    /// A duty on `from` waits on `to`. A wait never decides a level or a
    /// column.
    Wait,
}

/// One edge of a [`KanbanCardGraph`] or a [`KanbanBoardGraph`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanCardEdge {
    /// The sub-card, the linking card, or the waiting card, by node id.
    pub from: String,
    /// The parent, the linked card, or the card waited on, by node id.
    pub to: String,
    /// What the edge means.
    pub kind: KanbanCardEdgeKind,
    /// The thread entry on the focus that a link from another card names,
    /// by node id. Absent for every other edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// How many stored links the edge stands for, as the core read counts
    /// them. Absent on the wire when one.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub count: usize,
}

/// An edge's count when the wire carries none.
const fn one() -> usize {
    1
}

/// Whether an edge's count is the one the wire leaves out.
const fn is_one(count: &usize) -> bool {
    *count == 1
}

/// Whether the cards that wait on the focus were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KanbanWaitsOnFocus {
    /// Not read. A card that waits on the focus shows only when it is in the
    /// graph for another reason, so no such card is no proof that none waits.
    NotRead,
}

/// What a [`KanbanCardGraph`] or a [`KanbanBoardGraph`] left out. All zero
/// and `false` means the graph is complete.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanCardGraphLeftOut {
    /// Cards the reader may see past the read's bound.
    pub cards: usize,
    /// Ids around the focus the reader is not shown, as one count: a card the
    /// reader may not see, a gone one, or one that cannot be read.
    pub not_shown: usize,
    /// A tie read stopped at its bound, so more parents, sub-cards and links
    /// exist.
    pub ties_unread: bool,
    /// Links to or from something that is neither a card nor an entry on one.
    pub links_elsewhere: usize,
    /// Waits on a card outside the graph, or on something that is no card.
    pub waits_elsewhere: usize,
    /// Waits the reader may not be told of.
    pub waits_out_of_sight: usize,
    /// Duty rows that could not be read.
    pub duties_unreadable: usize,
    /// Archived cards the reader may see, left out of a board graph that does
    /// not take them in. Always zero in a card graph.
    pub archived: usize,
    /// Parent and link edges, in a board graph, from a shown card into a card
    /// the graph left out: archived and not taken in, or past the card bound.
    /// Always zero in a card graph.
    pub ties: usize,
}

/// The fingerprints of the board's declarations a reader holds. Each one that
/// differs from the desktop's comes back whole; one the reader does not hold
/// (`None`, or a column it has no order for) differs from every value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KanbanBoardHeld {
    /// The declared columns, their order lists aside.
    #[serde(default)]
    pub columns: Option<String>,
    /// Each column's "Your order", by column name.
    #[serde(default)]
    pub orders: std::collections::BTreeMap<String, String>,
    /// The runs.
    #[serde(default)]
    pub runs: Option<String>,
    /// The default recipients.
    #[serde(default)]
    pub recipients: Option<String>,
    /// The kinds, labels, colours and the Archived lane's switch.
    #[serde(default)]
    pub looks: Option<String>,
    /// Who the pickers offer: participants, sessions and aliases.
    #[serde(default)]
    pub people: Option<String>,
}

/// What a reader holding the board as of one write asks for: everything that
/// changed after it, and nothing else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KanbanBoardSinceRequest {
    /// The `at` of the last change set the reader holds; 0 when it holds
    /// nothing, which reads every live card.
    pub since: i64,
    /// The [`KanbanBoardChanges::store_id`] the reader's copy came from;
    /// `None` when it holds nothing. A `since` from another `work.db` means
    /// nothing here, so a reader naming one is answered whole.
    #[serde(default)]
    pub store_id: Option<String>,
    /// The declarations the reader holds.
    #[serde(default)]
    pub held: KanbanBoardHeld,
}

/// The board's kinds, labels, colours and the Archived lane's switch, as
/// [`KanbanBoard`] carries them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanBoardLooks {
    /// As [`KanbanBoard::archived_lane_shown`].
    pub archived_lane_shown: bool,
    /// As [`KanbanBoard::sub_cards_separate`].
    #[serde(default)]
    pub sub_cards_separate: bool,
    /// As [`KanbanBoard::card_kinds`].
    pub card_kinds: Vec<KanbanTag>,
    /// As [`KanbanBoard::entry_labels`].
    pub entry_labels: Vec<KanbanTag>,
    /// As [`KanbanBoard::colours`].
    pub colours: Vec<String>,
}

/// Who the board's pickers offer, as [`KanbanBoard`] carries it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanBoardPeople {
    /// As [`KanbanBoard::participants`].
    pub participants: Vec<String>,
    /// As [`KanbanBoard::sessions`].
    pub sessions: Vec<String>,
    /// As [`KanbanBoard::aliases`].
    pub aliases: std::collections::BTreeMap<String, String>,
}

/// Everything on the board that changed after a reader's `since`, as of one
/// write `at`. Cards come with their threads' texts left out
/// ([`KanbanFreeCard::thread_held`] false); a reader reads a card whole when
/// it opens it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanBoardChanges {
    /// The `work.db` write this read is pinned at: the reader's next `since`.
    pub at: i64,
    /// The `since` this answers. 0 when the answer is the whole board, which
    /// it is whenever the reader's `since` or `store_id` cannot be answered
    /// from: the reader then drops what it holds and keeps this instead.
    pub since: i64,
    /// Which `work.db` this is: the first version id of the first card it
    /// ever held, empty while it has held none. Kept with the reader's copy.
    pub store_id: String,
    /// The fingerprint of every card on the board at `at`, by id and
    /// `touched_seq` (`board_sync::board_digest`). A
    /// reader that computes another from its own copy has missed something
    /// and reads the board whole.
    pub ids_digest: String,
    /// How many cards are on the board at `at`, the Archived lane aside.
    pub open_count: usize,
    /// As [`KanbanBoard::person`].
    pub person: Option<String>,
    /// Run step cards on the board that changed since, or that the reader
    /// cannot hold because it holds nothing.
    pub cards: Vec<KanbanCard>,
    /// Cards tied to no run, on the board, that changed since.
    pub free_cards: Vec<KanbanFreeCard>,
    /// Cards that left the board since and are gone: deleted.
    pub removed: Vec<String>,
    /// Cards in the Archived lane that changed since, archived since
    /// included: off the board.
    pub archived: Vec<String>,
    /// How many cards the Archived lane holds.
    pub archived_count: usize,
    /// The declared columns, each with an empty order, when they differ from
    /// what the reader holds.
    pub columns: Option<Vec<KanbanColumn>>,
    /// Each column's "Your order" that differs from what the reader holds,
    /// by column name; an empty list for a column now holding no card.
    pub orders: std::collections::BTreeMap<String, Vec<String>>,
    /// Every run, when the runs differ from what the reader holds.
    pub runs: Option<Vec<KanbanRun>>,
    /// As [`KanbanBoard::recipients_default`], when it differs.
    pub recipients_default: Option<Vec<String>>,
    /// The board's looks, when they differ.
    pub looks: Option<KanbanBoardLooks>,
    /// Who the pickers offer, when it differs.
    pub people: Option<KanbanBoardPeople>,
    /// The fingerprints of everything above, for the reader's next ask.
    pub held: KanbanBoardHeld,
}

/// One page of the Archived lane asked for: `None` for the first, else the
/// `next` the previous page gave.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KanbanArchivedRequest {
    /// Where the page starts.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// How a board view keeps up, as `board.sync` declares it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSyncDecl {
    /// How often an open board view asks whether the board moved, in ms.
    pub mark_poll_ms: u64,
    /// How many bytes of cards one Archived lane page carries at most.
    pub archived_page_bytes: u64,
    /// How long a comment caller waits for confirmation, in milliseconds.
    pub comment_timeout_ms: u64,
}

/// One page of the Archived lane, most recently archived first, each card
/// with its thread's texts left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanArchivedPage {
    /// The `work.db` write this page is pinned at.
    pub at: i64,
    /// The cards on this page.
    pub cards: Vec<KanbanFreeCard>,
    /// Where the next page starts; `None` when this page ends the lane.
    pub next: Option<String>,
    /// How many cards the whole lane holds, so a reader knows what is left.
    pub total: usize,
}

/// The person moves one board card to another declared column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardMoveRequest {
    /// Work-graph node id of the card, as [`KanbanFreeCard::id`].
    pub card_id: String,
    /// The card version the person was shown. A card changed since is
    /// refused, so a move never lands on a card the person did not see.
    pub card_version: String,
    /// The declared column it goes to, by id; its own to reorder within it.
    pub column: String,
    /// Where in the column's "Your order" it goes, counted from 0 at the top;
    /// past the end is the end. Absent: a card entering the column arrives on
    /// top, and one already there stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<usize>,
}

/// The person pins a board card to the top of its column, or unpins it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardPinRequest {
    /// Work-graph node id of the card.
    pub card_id: String,
    /// The card version the person was shown. A card changed since is refused.
    pub card_version: String,
    /// `true` pins it; `false` unpins it.
    pub pinned: bool,
}

/// The person changes a board card's title, its text, or both. The earlier
/// text stays in the card's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardEditRequest {
    /// Work-graph node id of the card.
    pub card_id: String,
    /// The card version the person was shown. A card changed since is refused.
    pub card_version: String,
    /// The new title, one line; absent leaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The new text; absent leaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Replaces the card's links. If absent, deleting the last reference in
    /// the text removes its link, but never a link that had no reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<LinkRequest>>,
    /// Who the card itself goes to now, replacing who it went to; absent
    /// leaves them. Given on its own, never with a title, text or links, so
    /// each change has its own line in the thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec<String>>,
    /// Who besides the card's author may change its title and text,
    /// replacing who could; absent leaves them. Given on its own. Only the
    /// author names editors, and the person's own cards name none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editors: Option<Vec<String>>,
    /// Give an agent card to the project permanently, on its own without other edits.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub make_project_owned: bool,
}

impl CardEditRequest {
    /// Every desktop path the edit would attach: each file it links.
    #[must_use]
    pub fn sent_paths(&self) -> Vec<String> {
        self.links.as_deref().map(linked_paths).unwrap_or_default()
    }
}

/// The person sets a board card's kind or colour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardStyleRequest {
    /// Work-graph node id of the card.
    pub card_id: String,
    /// The card version the person was shown. A card changed since is refused.
    pub card_version: String,
    /// A declared card kind; `""` clears it; absent leaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// One of the board's colours; `""` clears it; absent leaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
}

/// The person puts a board card under another card, or takes it out from
/// under its parent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardReparentRequest {
    /// Work-graph node id of the card.
    pub card_id: String,
    /// The card version the person was shown. A card changed since is refused.
    pub card_version: String,
    /// Work-graph node id of the card to put it under; absent takes it out
    /// from under its parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

/// One stored version of a card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanCardVersion {
    /// The version's id.
    pub version: String,
    /// Who wrote it.
    pub author: String,
    /// Its title.
    pub title: Option<String>,
    /// Its text.
    pub body: String,
    /// Its column.
    pub column: Option<String>,
    /// Archived in this version.
    pub archived: bool,
    /// Pinned in this version.
    pub pinned: bool,
    /// Its kind.
    pub kind: Option<String>,
    /// Its colour.
    pub colour: Option<String>,
    /// The `work.db` write it was made at.
    pub written_seq: i64,
    /// The write that replaced it; `None` for the version now.
    pub replaced_seq: Option<i64>,
}

/// One change the person makes to the board's columns. Column changes are the
/// person's alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum BoardColumnRequest {
    /// Adds a column after every other.
    Add {
        /// The id cards store; it cannot change later.
        name: String,
        /// The words the board shows; absent shows the id.
        #[serde(default)]
        label: Option<String>,
    },
    /// Changes the words the board shows for a column.
    Rename {
        /// The column's id.
        name: String,
        /// The new words; absent shows the id.
        #[serde(default)]
        label: Option<String>,
    },
    /// Puts every column in this order.
    Reorder {
        /// Every column's id once, left to right.
        names: Vec<String>,
    },
    /// Hides a column, or shows it again.
    Hide {
        /// The column's id.
        name: String,
        /// `true` hides it.
        hidden: bool,
    },
    /// Makes a column's cards the person's alone, or open to agents.
    Private {
        /// The column's id.
        name: String,
        /// `true` makes it the person's alone.
        private: bool,
    },
    /// Gives a column one of the board's colours, or none.
    Colour {
        /// The column's id.
        name: String,
        /// A colour the board offers; absent clears it.
        #[serde(default)]
        colour: Option<String>,
    },
    /// Removes a column; refused while any card sits in it.
    Remove {
        /// The column's id.
        name: String,
    },
}

/// The person shows or hides the Archived lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchivedLaneRequest {
    /// `true` shows it.
    pub shown: bool,
}

/// The person shows sub-cards as their own cards, or inside their parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubCardsRequest {
    /// `true` shows each sub-card as its own card, with a chip naming its
    /// parent.
    pub separate: bool,
}

/// The person takes a session off the board; the answer names the session
/// removed, by its bound name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSessionRemoveRequest {
    /// The session's name, or an older name of it.
    pub name: String,
}

/// One change the person makes to the board's colours, card kinds or entry
/// labels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum BoardTagRequest {
    /// Offers one more colour.
    AddColour {
        /// The colour's name, as the theme knows it.
        name: String,
    },
    /// Stops offering a colour.
    RemoveColour {
        /// The colour's name.
        name: String,
    },
    /// Declares a card kind, or changes its words and colour.
    SetKind {
        /// Its id.
        name: String,
        /// Its words; absent shows the id.
        #[serde(default)]
        label: Option<String>,
        /// One of the board's colours; absent for none.
        #[serde(default)]
        colour: Option<String>,
    },
    /// Removes a card kind.
    RemoveKind {
        /// Its id.
        name: String,
    },
    /// Declares an entry label, or changes its words and colour.
    SetLabel {
        /// Its id.
        name: String,
        /// Its words; absent shows the id.
        #[serde(default)]
        label: Option<String>,
        /// One of the board's colours; absent for none.
        #[serde(default)]
        colour: Option<String>,
    },
    /// Removes an entry label.
    RemoveLabel {
        /// Its id.
        name: String,
    },
}

/// The person archives one board card: it leaves the board, and nothing on it
/// is deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardArchiveRequest {
    /// Work-graph node id of the card, as [`KanbanFreeCard::id`].
    pub card_id: String,
    /// The card version the person was shown. A card changed since is refused.
    pub card_version: String,
}

/// A board card as a move, an archive, a restore, a pin, an edit or a style
/// change left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardChangeOutcome {
    /// Keys removed with their last reference during a text-only edit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped_links: Vec<String>,
    /// Work-graph node id of the card.
    pub card_id: String,
    /// The card's version now, as [`KanbanFreeCard::version`].
    pub version: String,
    /// The column it is in now.
    pub column: String,
    /// Whether it is off the board.
    pub archived: bool,
    /// Whether it is pinned.
    #[serde(default)]
    pub pinned: bool,
    /// Its title now.
    #[serde(default)]
    pub title: Option<String>,
    /// Its kind now.
    #[serde(default)]
    pub kind: Option<String>,
    /// Its colour now.
    #[serde(default)]
    pub colour: Option<String>,
    /// Why what a move, an archive or a restore released was not pushed to the
    /// agents it held. The write stands, and each of them is handed its work by
    /// its next event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_push_failed: Option<String>,
    /// Present when who runs under a name an edit of who the card goes to
    /// added could not be checked. The write is stored then; an added name
    /// not running refuses the edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_held: Option<NotHeld>,
}

/// A move keeps the card state separate from the person who requested it,
/// because a no-op preserves the existing card version and its author.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardMoveOutcome {
    /// The card state, kept at the top level on the wire for existing clients.
    #[serde(flatten)]
    pub card: CardChangeOutcome,
    /// Who requested the move, even when it wrote nothing.
    pub actor: String,
    /// Whether the move wrote a column change or an order.
    pub changed: bool,
    /// What the queue left undone beside the move, which stands: its declared column takes no
    /// card, or the free cards under this card could not be moved with it, and why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_warning: Option<String>,
}

/// The person makes a board card, with any files they added in the composer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardCreateRequest {
    /// A key the composer made for this card. The same key sent again is the
    /// same card, so a send that got no reply is never saved twice.
    pub key: String,
    /// One plain line.
    pub title: String,
    /// The card's Details; may be blank.
    #[serde(default)]
    pub body: String,
    /// The declared column it starts in, by id.
    pub column: String,
    /// Who the card goes to, as [`CardAnswerRequest::to`]; absent, the
    /// declared default recipients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec<String>>,
    /// Absolute paths of files on the desktop, each checked before the card is
    /// written, attached to the card as it is made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    /// What the card's text links to; see [`LinkRequest`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRequest>,
}

impl CardCreateRequest {
    /// Every desktop path the card would attach: its files and each file it
    /// links. A host that only lets files in from open folders checks all.
    #[must_use]
    pub fn sent_paths(&self) -> Vec<String> {
        let mut paths = self.attachments.clone();
        paths.extend(linked_paths(&self.links));
        paths
    }
}

/// One link the person's text makes, as the composer sends it: the text holds
/// `[label](./ref/<key>)`, and this says what `key` points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkRequest {
    /// Unique within the item: ASCII letters, digits, `-` and `_`.
    pub key: String,
    /// What it points at.
    pub target: LinkRequestTarget,
}

/// What a link points at, as the composer sends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LinkRequestTarget {
    /// A board card, by work-graph id.
    Card {
        /// The card's id.
        id: String,
        /// The title a screen read with the link and sends back with it.
        /// Taken and ignored: the link stores only the id, and a read names
        /// the card by its title then.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// A comment, question, answer or outcome, by work-graph id.
    Comment {
        /// The entry's id.
        id: String,
    },
    /// A file on the desktop. It is attached with the item, pinned to the
    /// commit that holds it, or by its bytes when no commit does; a file
    /// already on the card at that commit is reused.
    File {
        /// Absolute path of the file on the desktop.
        path: String,
        /// The lines; absent for the whole file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<LinkLines>,
        /// The branch to compare "changed since" with when the repository's
        /// `HEAD` is on no branch; absent, such a link is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    /// A person or an agent picked with "@": on the card, or among
    /// whom the item is sent to. The link names them; only `to` sends.
    Person {
        /// The name they were picked under.
        name: String,
        /// Their board identity, a UUID, when the picker knew it; the write
        /// refuses one that is not the id `name` writes under.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
}

/// The line chooser asks what linking a file would pin, before any lines are
/// picked and with nothing written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkProbeRequest {
    /// Absolute path of the file on the desktop.
    pub path: String,
    /// As [`LinkRequestTarget::File`]'s `branch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// A range of lines, 1-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkLines {
    /// The first line.
    pub start: u32,
    /// The last line.
    pub end: u32,
}

/// One link an item's text makes, as the board shows it: the text holds `[label](./ref/<key>)`,
/// and this says what `key` points at. The keys must match the references in the text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanLink {
    /// Unique within the item.
    pub key: String,
    /// What it points at.
    pub target: KanbanLinkTarget,
}

/// What a link points at, as the board shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KanbanLinkTarget {
    /// A board card.
    Card {
        /// The card's work-graph id.
        id: String,
        /// The card's title at this read, archived or not, so a screen can
        /// name a card its board copy does not hold; absent once the card is
        /// deleted. Never stored: a link holds only the id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// A comment, question, answer or outcome, and the card it is on.
    Comment {
        /// The entry's work-graph id.
        id: String,
        /// Which of them, so a screen can name one the board does not show;
        /// absent when its id does not say.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entry: Option<KanbanLinkedEntry>,
        /// The work-graph id of the card the entry is on; absent on a link
        /// stored before links named it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        card_id: Option<String>,
    },
    /// A file, through the attachment that pins it; it is in the card's
    /// files.
    File {
        /// The attachment's work-graph id.
        attachment_id: String,
        /// The lines; absent for the whole file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<LinkLines>,
    },
    /// A person or an agent, by board identity; the name is looked up when
    /// it is shown.
    Person {
        /// Their board identity, a UUID.
        id: String,
        /// The name the board knows them by at this read, so a rename shows
        /// on old items too; absent when no name writes under the id now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Something the reader may not see: the link exists, and nothing of what
    /// it points at is said.
    Unseen,
}

/// Which thread item a link names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KanbanLinkedEntry {
    /// A comment.
    Comment,
    /// A question.
    Question,
    /// A reply to a question.
    Answer,
    /// An outcome.
    Outcome,
}

/// The desktop path of every file `links` names.
#[must_use]
pub fn linked_paths(links: &[LinkRequest]) -> Vec<String> {
    links
        .iter()
        .filter_map(|l| match &l.target {
            LinkRequestTarget::File { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect()
}

/// The person comments on a card, with any files they added in the composer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardCommentRequest {
    /// Work-graph node id of the card.
    pub card_id: String,
    /// A key the composer made for this comment, as [`CardCreateRequest::key`].
    pub key: String,
    /// The comment; never blank.
    pub text: String,
    /// Who the comment goes to, as [`CardAnswerRequest::to`]; absent, the
    /// declared default recipients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec<String>>,
    /// Absolute paths of files on the desktop, each checked before the comment
    /// is written, attached to the comment.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    /// Marked copies sent with the comment, each attached to it and linked to
    /// the file it was made from, in the same write as the comment.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markups: Vec<MarkupCopy>,
    /// One of the board's declared entry labels, shown with the comment and
    /// in its notification; absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// What the comment's text links to; see [`LinkRequest`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRequest>,
}

impl CardCommentRequest {
    /// Every desktop path the comment would attach: its files, each marked
    /// copy, each original not on the card yet, and each file it links. A
    /// host that only lets files in from open folders checks all of them,
    /// not the first list alone.
    #[must_use]
    pub fn sent_paths(&self) -> Vec<String> {
        let mut paths = self.attachments.clone();
        for markup in &self.markups {
            paths.push(markup.path.clone());
            if let MarkupOriginal::File { path } = &markup.original {
                paths.push(path.clone());
            }
        }
        paths.extend(linked_paths(&self.links));
        paths
    }
}

/// One marked copy the person sends with a comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkupCopy {
    /// Absolute path of the marked copy on the desktop.
    pub path: String,
    /// The file it was made from.
    pub original: MarkupOriginal,
}

/// The file a marked copy was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MarkupOriginal {
    /// A file already on the card or in its thread, by attachment id.
    Attachment {
        /// Work-graph node id of the attachment.
        attachment_id: String,
    },
    /// A file on the desktop that is not on the card yet: it is attached to
    /// the comment beside its copy.
    File {
        /// Absolute path of the original on the desktop.
        path: String,
    },
}

/// What a card or a comment the person wrote became.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardWriteOutcome {
    /// Work-graph node id of the card or the comment written.
    pub node_id: String,
    /// Work-graph node id of the card it is, or is on.
    pub card_id: String,
    /// How many files were attached with it.
    pub attached: usize,
    /// Present when a default recipient was left out because it is not
    /// running now, or when who runs under its names could not be checked.
    /// The write is stored either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_held: Option<NotHeld>,
}

/// What the core told the sender of a stored write about its names: a reply's
/// asker not running now, defaults left out because they are not running, or
/// that who runs could not be checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotHeld {
    /// Each such name. Empty when who runs could not be checked, or when the
    /// note names each name itself.
    pub names: Vec<String>,
    /// What that means for the write.
    pub note: String,
}

/// What a delete closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardDeleteOutcome {
    /// Work-graph node id of the deleted card.
    pub card_id: String,
    /// How many nodes closed: the card and every node of its thread.
    pub nodes_closed: usize,
    /// Each duty of the card still open, by node id, so the person who deleted it
    /// hears what is still owed: rows that could not be read, or every duty when
    /// the queue's step after the delete did not run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assignments_left: Vec<String>,
    /// Each duty of the card the delete ended, by node id: kept, in the queue's
    /// finished state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub duties_ended: Vec<String>,
    /// Why the queue's step after the delete failed, or a row on the board it could
    /// not read. The delete stands, the duties it did not end are in
    /// `assignments_left`, and an agent holding that work may not be told when it
    /// is freed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_push_failed: Option<String>,
}

/// What the developer presents to start one DECLARED workflow at one corpus scope.
///
/// NEITHER `Serialize` NOR `Debug`: [`Self::capability`] is a live credential, and both traits are
/// how a secret reaches a log line, an error context or a response body. The wire direction is
/// inbound only, so neither is needed to serve the route.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowStartRequest {
    /// Id of a workflow declared in `settings.db`.
    pub workflow_id: String,
    /// Artifact the capability was minted for.
    pub artifact_id: String,
    /// Branch the capability was minted for.
    pub branch: String,
    /// Snapshot the capability was minted for.
    pub snapshot: i64,
    /// Token from `hylla capability mint`. Secret: never stored, never echoed, never logged.
    pub capability: String,
    /// Replay seed pinning every conditional predicate's clock and rng for this run.
    pub hook_seed: u64,
}

/// Where a started run got to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowStartOutcome {
    /// The run the grant admitted — the join key into the event log and the board.
    pub run_id: String,
    /// `completed`, `failed`, `cancelled` or `suspended`.
    pub status: String,
    /// Failure detail when `failed`. Reported rather than dropped: a disposition whose reason is
    /// invisible is a silent cap.
    pub error: Option<String>,
    /// The declared gate's step key when `suspended`; without it the caller could not name the gate
    /// an answer resumes.
    pub waiting_step: Option<String>,
}

/// A page of [`WorkflowEvent`]s from the `events_after` cursor stream
/// (event_log.rs:90). `truncated` propagates the storage-layer no-silent-cap
/// signal LOUD: `true` iff a caller-supplied `limit` clipped
/// the drain, so the FE knows to page again rather than assume it saw the tail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowEventPage {
    /// The events, ordered by `id` (== emission order).
    pub items: Vec<WorkflowEvent>,
    /// `true` iff `limit` clipped the result — never a silent cap.
    pub truncated: bool,
}

#[cfg(test)]
mod tests {
    #[test]
    fn empty_search_pages_report_the_answering_index_mode() {
        use hylla_model::{Page, VectorSearchMode};
        let approximate = VectorSearchMode::Approximate {
            candidates: std::num::NonZeroU32::MIN,
        };
        for (mode, expected) in [(VectorSearchMode::Exact, false), (approximate, true)] {
            let vector = super::SearchAnswer::from_meaning(
                hylla_search::MeaningAnswer {
                    page: Page {
                        items: vec![],
                        next_cursor: None,
                        truncated: false,
                    },
                    limited: None,
                },
                mode,
            );
            let mixed = super::SearchAnswer::from(hylla_search::MixedPage {
                page: Page {
                    items: vec![],
                    next_cursor: None,
                    truncated: false,
                },
                approximate: expected,
                limited: None,
            });
            for answer in [vector, mixed] {
                let wire = serde_json::to_value(answer).expect("search response");
                assert_eq!(wire["approximate"], expected, "{mode:?}: {wire}");
            }
        }
    }

    use pretty_assertions::assert_eq;

    use super::*;

    /// An edge's count is on the wire only when it is above one, and an edge
    /// that carries none reads as one.
    #[test]
    fn a_card_edge_carries_its_count_only_above_one() {
        let edge = |count| KanbanCardEdge {
            from: "a".into(),
            to: "b".into(),
            kind: KanbanCardEdgeKind::Link,
            entry: None,
            count,
        };
        for (count, wire) in [
            (
                1,
                serde_json::json!({"from": "a", "to": "b", "kind": "link"}),
            ),
            (
                3,
                serde_json::json!({"from": "a", "to": "b", "kind": "link", "count": 3}),
            ),
        ] {
            let value = serde_json::to_value(edge(count)).expect("to_value");
            assert_eq!(value, wire, "count {count}");
            let back: KanbanCardEdge = serde_json::from_value(wire).expect("from_value");
            assert_eq!(back, edge(count), "count {count}");
        }
    }

    #[test]
    fn parse_node_id_round_trips_a_plain_string() {
        let id = parse_node_id("github.com/me/foo@main/lib.rs").expect("parses");
        assert_eq!(id.as_str(), "github.com/me/foo@main/lib.rs");
    }

    /// `payload` serializes as a first-class JSON value, NOT a re-encoded
    /// string: the object survives a JSON round-trip byte-exact (the
    /// double-encoding falsifier target for K1).
    #[test]
    fn workflow_event_payload_is_not_double_encoded() {
        let ev = WorkflowEvent {
            id: "0190-a".into(),
            ts_ms: 42,
            scope: "step".into(),
            run_id: Some("r1".into()),
            workflow: Some("wf".into()),
            step_key: Some("root/a".into()),
            name: "step_completed".into(),
            payload: serde_json::json!({"nested": {"n": 1}, "arr": [true, null]}),
            caused_by: Some("0190-0".into()),
        };
        let v = serde_json::to_value(&ev).expect("to_value");
        // The `payload` field is an OBJECT in the serialized form, never a
        // JSON string holding escaped JSON.
        assert!(
            v["payload"].is_object(),
            "payload must be a JSON object, got {:?}",
            v["payload"]
        );
        assert_eq!(v["payload"]["nested"]["n"], serde_json::json!(1));
        let back: WorkflowEvent = serde_json::from_value(v).expect("from_value");
        assert_eq!(back, ev);
    }

    /// WIRE CONTRACT (CG-3): the serialized keys are exactly
    /// `include_concept_groups` (request) and `concept_groups` (response) —
    /// derived from the field names, with NO serde rename/alias. CG-7a's
    /// TypeScript must match these byte-for-byte, so this test is the oracle
    /// that catches any drift on either side.
    #[test]
    fn concept_group_wire_keys_are_the_field_names() {
        let q: GraphViewQuery = serde_json::from_value(serde_json::json!({
            "scope": Scope::Corpus,
            "include_concept_groups": true,
        }))
        .expect("request deserializes under the exact wire key");
        assert!(q.include_concept_groups);

        let v = serde_json::to_value(GraphView {
            nodes: Vec::new(),
            edges: Vec::new(),
            node_total: 0,
            edge_total: 0,
            truncated: false,
            excluded: GraphExclusions::default(),
            concept_groups: Vec::new(),
        })
        .expect("to_value");
        let keys: Vec<&str> = v
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        // Exact key SET, not a containment check: an added bridge key fails.
        assert_eq!(
            keys,
            vec![
                "nodes",
                "edges",
                "node_total",
                "edge_total",
                "truncated",
                "excluded",
                "concept_groups",
            ]
        );
    }

    /// FAIL-LOUD WIRE (CG-3b): a stale pre-rename request key is a typed
    /// deserialization REJECTION, never a defaulted success. The oracle for
    /// the measured "HTTP 200 with concept groups silently omitted" defect.
    ///
    /// The stale literal is assembled from fragments so the vacated token
    /// stays absent from this crate's bytes (CG-3's `rg -i` sweep must read
    /// ZERO); the mechanism under test is key-UNKNOWN-ness, not that one key.
    #[test]
    fn a_stale_unknown_request_key_is_rejected_not_silently_defaulted() {
        let stale_key = concat!("include_", "commun", "ities");
        let scope = serde_json::to_value(Scope::Corpus).expect("scope serializes");

        let mut stale = serde_json::Map::new();
        stale.insert("scope".to_string(), scope.clone());
        stale.insert(stale_key.to_string(), serde_json::Value::Bool(true));
        let err = serde_json::from_value::<GraphViewQuery>(serde_json::Value::Object(stale))
            .expect_err("a stale wire key must be REJECTED, never coerced to the default");
        assert!(
            err.to_string().contains(stale_key),
            "the error must NAME the unknown field, got: {err}"
        );

        // The diagnostic names the FIELD; it must never echo the
        // submitted VALUE back out of the parse boundary.
        let sentinel = "hylla-cg3b-value-sentinel";
        let mut leaky = serde_json::Map::new();
        leaky.insert("scope".to_string(), scope.clone());
        leaky.insert(
            stale_key.to_string(),
            serde_json::Value::String(sentinel.to_string()),
        );
        let err = serde_json::from_value::<GraphViewQuery>(serde_json::Value::Object(leaky))
            .expect_err("rejected regardless of the value's type");
        assert!(
            !err.to_string().contains(sentinel),
            "unknown-field error leaked a submitted value: {err}"
        );

        // The VALID shape is untouched: the current key still works...
        let mut ok = serde_json::Map::new();
        ok.insert("scope".to_string(), scope.clone());
        ok.insert(
            "include_concept_groups".to_string(),
            serde_json::Value::Bool(true),
        );
        let q: GraphViewQuery = serde_json::from_value(serde_json::Value::Object(ok))
            .expect("the current wire key still deserializes");
        assert!(q.include_concept_groups);

        // ...and OMITTING it stays legal (absence defaults; only an UNKNOWN
        // key is an error).
        let mut absent = serde_json::Map::new();
        absent.insert("scope".to_string(), scope);
        let q: GraphViewQuery = serde_json::from_value(serde_json::Value::Object(absent))
            .expect("omission stays legal");
        assert!(!q.include_concept_groups);
        assert!(q.kinds.is_empty());
        assert!(
            !q.include_packages,
            "the background kinds stay out unless asked for"
        );
    }

    /// `WorkflowEventPage` carries the truncated flag through serde untouched.
    #[test]
    fn workflow_event_page_truncated_round_trips() {
        let page = WorkflowEventPage {
            items: vec![],
            truncated: true,
        };
        let back: WorkflowEventPage =
            serde_json::from_value(serde_json::to_value(&page).unwrap()).unwrap();
        assert!(back.truncated);
    }
}
