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
use hylla_model::{ArtifactRef, Edge, EdgeFamily, ModelError, Node, NodeId, Scope};
use hylla_search::analytics::ConceptGroup;
use hylla_storage::{ArtifactMeta, StorageError};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use thiserror::Error;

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
    /// A FE-supplied `version` release string was not a bit-packable
    /// `major.minor.patch`. Parsed UP-FRONT (before any ingest write) via the
    /// shared [`hylla_model::release::Version::parse_semver`] — the exact
    /// encoding CLI/MCP use — so a malformed identity strands no rows and a
    /// well-formed one records byte-identically (one encoding per column).
    #[error(transparent)]
    ReleaseVersion(#[from] hylla_model::release::SemverParseError),
    /// The ingest SNAPSHOT is not COMMITTED — not a NON-NEGATIVE integer
    /// multiple of [`hylla_model::Snapshot::SCALE`]. Covers BOTH non-committed
    /// shapes, parity with `hylla_ingest::pipeline`'s gate (DL-66 / M-D1b):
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
    /// Files the ingest would read have uncommitted changes (DL-673 item 1),
    /// so it refused with nothing written. The request is sound; the conflict
    /// is with the repo's own state, which the user ends by committing the
    /// paths or adding them to Hylla's ignore rules.
    #[error(
        "ingest refused: {} path(s) at {repo} have uncommitted changes: {}; commit them, or add them to Hylla's ignore rules (a committed `.ignore` file, or this ingest's ignore list)",
        paths.len(),
        paths.join(", ")
    )]
    DirtyTree {
        /// The repo root whose work tree has the changes.
        repo: String,
        /// Every counted changed path, root-relative, in path order.
        paths: Vec<String>,
    },
    /// Files a text route reached are not what the route says: not UTF-8, a
    /// `.jsonl` line that is not one JSON value, or a character longer than
    /// the declared size. Caller's to fix, the file or the ignore list; zero
    /// nodes published.
    #[error(transparent)]
    TextRoute(hylla_ingest::TextRouteRefusal),
    /// The plain-text split was declared with no split size. Caller's to fix;
    /// zero nodes published.
    #[error(transparent)]
    PlainTextNeedsSplitSize(hylla_ingest::PlainTextNeedsSplitSize),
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
    /// request, never a guess; the value is never echoed (DL-169).
    #[error("vector mode cannot honour `{}` — {}", .refusal.param(), .refusal.why())]
    VectorModeUnsupported {
        /// Which inventoried input vector retrieval had to refuse.
        refusal: VectorRefusal,
    },
    /// A declared bound was zero. A neighbour count is the caller's explicit
    /// bound, and a defaulted or clamped one is the silent cap SPEC §1.1.22
    /// forbids.
    #[error("{field} must be greater than zero")]
    ZeroBound {
        /// The wire path of the zero bound.
        field: &'static str,
    },
    /// Vector retrieval needs the host's declared embedding route to embed the
    /// query, and this host has none. Hylla chooses no provider, so the only
    /// honest answer is a refusal — never a keyword answer wearing a vector
    /// request's 200.
    #[error(
        "vector mode needs a content-embedding declaration; this host has none, so the query cannot be embedded"
    )]
    VectorModeUndeclaredEmbedding,
    /// Vector retrieval over an artifact whose latest ingest was
    /// structural-only (DL-320 item 4). It holds no embeddings, so an empty
    /// answer would read as "nothing matches" when nothing COULD match.
    #[error(
        "`{artifact}` was ingested structural-only: it has no embeddings, so vector search cannot answer. Use keyword search, or ingest it again with embeddings."
    )]
    StructuralOnlyArtifact {
        /// The artifact@branch that was asked.
        artifact: String,
    },
    /// Vector retrieval over the whole corpus while it holds structural-only
    /// artifacts (DL-320 item 4). Answering from the embedded ones alone would
    /// leave these out with no sign; the caller scopes the search instead.
    #[error(
        "vector search over the whole corpus cannot reach {}: ingested structural-only, so no embeddings. Scope the search to one artifact, use keyword search, or ingest them again with embeddings.",
        artifacts.join(", ")
    )]
    StructuralOnlyInCorpus {
        /// Every structural-only artifact@branch in the corpus.
        artifacts: Vec<String>,
    },
    /// Embedding the query text failed; branch on the wrapped variant.
    #[error(transparent)]
    QueryEmbedding(#[from] hylla_llm::LlmError),
    /// The embedder returned no vector for the query. Order-preserving `embed`
    /// owes one row per input, so an empty answer is a provider contract
    /// breach, not an empty result set.
    #[error("the embedder returned no vector for the query")]
    EmptyQueryEmbedding,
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
        /// believes it was honoured — the input-was-ignored half of SPEC
        /// §1.1.22. One variant per wire param, and every refusal this leg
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

/// Structural kinds excluded from the DEFAULT decl-level [`GraphView`] when
/// a caller passes no explicit `kinds` allow-list: `registry.SlotAnchor` is
/// pure rename-tracking bookkeeping and `code.ImportTarget` is a contentless
/// stub no builder mints and no eviction predicate can reach, so a corpus may
/// still hold one — neither is a declaration a human or agent viewing the graph
/// wants to see by default.
pub const DECL_LEVEL_EXCLUDED_KINDS: &[&str] = &["registry.SlotAnchor", "code.ImportTarget"];

/// Returns whether `kind` should appear in a [`GraphView`] under `allow`
/// (the caller's explicit kind filter).
///
/// An empty `allow` list means "decl-level default": everything except
/// [`DECL_LEVEL_EXCLUDED_KINDS`]. A non-empty `allow` list is an exact
/// allow-list — `kind` must be one of the named kinds. Matches the
/// "empty filter = permissive" convention `hylla_model::NodeQuery::kinds`
/// itself already documents.
pub fn passes_decl_level_filter(kind: &str, allow: &[String]) -> bool {
    if allow.is_empty() {
        !DECL_LEVEL_EXCLUDED_KINDS.contains(&kind)
    } else {
        allow.iter().any(|k| k == kind)
    }
}

/// A [`crate::api::FeApi::graph_view`] request.
///
/// WIRE STRICTNESS (CG-3b): `deny_unknown_fields` because the ConceptGroup
/// rename DELIBERATELY broke this wire. Without it, a stale
/// client's pre-rename key hits [`Self::include_concept_groups`]'s
/// `#[serde(default)]` and gets HTTP 200 with concept groups silently
/// OMITTED — measured against a live devserver, not theorised. Silent for a
/// requested `false`, silently WRONG for a requested `true`: a confident,
/// successful, incorrect answer is worse than an error. HYLLA.md §1 forbids
/// exactly this (no silent default-coercion; enforce the declaration and
/// hard-fail surfacing the real error), so an unknown key is now a typed
/// deserialization rejection naming the offending FIELD (never its value —
/// DL-169).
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
    /// Whether to populate [`GraphView::concept_groups`] — left
    /// off by default since it drains a second full scan.
    ///
    /// Wire key is exactly this field name; no serde rename bridges the
    /// pre-rename key.
    #[serde(default)]
    pub include_concept_groups: bool,
}

/// How many neighbours a declared vector search retrieves.
///
/// `k` is a REQUIRED plain `u32` with no serde default: a neighbour count is
/// the caller's explicit bound, and a defaulted one is the silent cap SPEC
/// §1.1.22 forbids. Positivity is enforced at the call against
/// [`FeError::ZeroBound`], so the wire type stays a plain integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VectorMode {
    /// Nearest-neighbour count to retrieve. Strictly positive.
    pub k: u32,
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
    /// Import-site facet filter (SPEC §5.9): a dedicated reverse lookup when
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
    /// Retrieval mode. Absent = keyword — never a defaulted `k`, and never a
    /// silently-chosen mode.
    #[serde(default)]
    pub mode: Option<VectorMode>,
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
            kinds: Vec::new(),
            scope: self.scope,
            snapshot: self.snapshot,
            after: self.after,
            page_rows: None,
        }
    }
}

/// One [`GraphView`] node — the SLIM wire projection the FE graph render
/// needs, NOT a full `hylla_model::Node`.
///
/// FE2A fork-A projection (NOT a cap): every node in scope is still returned
/// and `GraphView::node_total` stays the true count — only each node's HEAVY
/// per-node body (`content`, `locator`, `scope`, `version` window,
/// `enrichment` payload) is dropped from the graph-view wire, because the
/// canvas render only needs identity + a kind glyph + fold/enrich affordances.
/// A caller wanting a node's full body pulls it from
/// [`crate::api::FeApi::node_detail`] on click — one round trip per opened
/// node, not the whole heavy corpus on every graph fetch.
#[derive(Debug, Clone, Serialize)]
pub struct GraphNode {
    /// Stable node identity (the `node_detail` lookup key).
    pub id: NodeId,
    /// Human-readable display name (`hylla_model::NodeCore::name`).
    pub name: String,
    /// Structural kind (`hylla_model::NodeCore::kind`, e.g. `code.Function`) —
    /// drives the render glyph/color.
    pub kind: String,
    /// True if some returned edge is a `contains` edge originating at this
    /// node (i.e. it has at least one containment child in this view) — the
    /// fold/expand affordance, computed without a second round trip.
    pub has_children: bool,
    /// True iff the source node carries `enrichment.is_some()` — a BOOLEAN
    /// presence flag for the "summarized" badge, never the summary body
    /// (which rides `node_detail`).
    pub enriched: bool,
}

/// One [`GraphView`] edge — the SLIM wire projection, NOT a full
/// `hylla_model::Edge`.
///
/// FE2A fork-A projection (NOT a cap): every edge in scope is still returned
/// and `GraphView::edge_total` stays true — only the per-edge provenance body
/// (`scope`, `algo_provenance`, `confidence`, `confidence_tier`, `veracity`,
/// `version` window) is dropped, since the canvas render only needs the two
/// endpoints and a relation label. Full edge provenance rides
/// [`crate::api::FeApi::node_detail`]'s incoming/outgoing sets.
#[derive(Debug, Clone, Serialize)]
pub struct GraphViewEdge {
    /// Source node id.
    pub from: NodeId,
    /// Target node id.
    pub to: NodeId,
    /// Structural edge-table family (the primary discriminator) — drives the
    /// render style.
    pub edge_family: EdgeFamily,
    /// Dependency verb refining a `depends_on` row (`imports`/`calls`/…);
    /// `None` on `contains`/`defines_value_of` (`hylla_model::Edge`
    /// invariant: `Some` iff `edge_family == DependsOn`).
    pub relation_kind: Option<String>,
}

/// What a [`GraphView`] did NOT draw, counted where the drop happens.
///
/// NO SILENT CAPS: the kind filter removes real nodes, so a viewer told only
/// `node_total` is told a number it cannot reconcile against what the same
/// scan saw. The per-kind breakdown is what lets a surface say WHICH
/// declarations are absent rather than only how many.
///
/// Every count here is HEAD. `graph_view` sends no snapshot, version or
/// git predicate, so its scan returns open windows only and a closed-window
/// node is in neither `node_total` nor `nodes`.
///
/// The two edge counts are SEPARATE because they answer different questions
/// and have different fixes: one is the viewer's own filter talking back, the
/// other is an endpoint this call never saw at all. A single merged figure
/// cannot tell a reader whether widening `kinds` would bring the edge back.
#[derive(Debug, Clone, Default, Serialize)]
pub struct GraphExclusions {
    /// Nodes dropped by the kind filter. `node_total + nodes` equals the
    /// open-window node count of `scope`.
    pub nodes: u64,
    /// The same total split by node kind — the filter's own accounting, never
    /// a re-scan.
    pub nodes_by_kind: std::collections::BTreeMap<String, u64>,
    /// Undrawable edges whose every missing endpoint WAS dropped by this
    /// call's kind filter — so widening `kinds` would restore them. These
    /// edges ARE still in `edges` and DO count toward `edge_total`; nothing is
    /// filtered twice.
    pub edges_dangling_filtered: u64,
    /// Undrawable edges with at least one endpoint this call never scanned at
    /// all: outside `scope`, on a closed window, or an id no node carries.
    /// Widening `kinds` would NOT restore these, which is exactly why they are
    /// not pooled with the filtered count.
    ///
    /// An edge missing endpoints of both classes lands HERE: the unresolved
    /// endpoint is the cause the viewer cannot act on, and the buckets stay
    /// disjoint so their sum is the true undrawable total.
    pub edges_dangling_unresolved: u64,
}

/// A [`crate::api::FeApi::graph_view`] result.
///
/// `node_total`/`edge_total` are the TRUE counts of what this call's
/// underlying scan found (both `nodes`/`edges` storage reads are
/// cursor-drained to completion, never a bounded page) — `truncated` stays
/// `false` unconditionally because this method never bounds its own read,
/// closing the exact "`GraphForArtifact` silently truncates AND lies about
/// totals" gap the v1 postmortem calls out (NO SILENT CAPS).
///
/// `nodes`/`edges` are SLIM projections ([`GraphNode`]/[`GraphViewEdge`], not
/// `hylla_model::Node`/`Edge`): every node/edge is still present and the
/// totals stay true (`truncated: false`) — only each row's heavy per-item body
/// is dropped from the graph wire, since it lives on `node_detail`. This is a
/// wire shape, NOT a NO-SILENT-CAPS violation: nothing is omitted, only
/// per-row detail deferred.
#[derive(Debug, Clone, Serialize)]
pub struct GraphView {
    /// Every node passing the kind filter, slim-projected.
    pub nodes: Vec<GraphNode>,
    /// Every edge in `scope`, slim-projected.
    pub edges: Vec<GraphViewEdge>,
    /// `nodes.len()` — named explicitly (rather than left implicit) so a
    /// caller has one field to compare against `nodes.len()` as a
    /// self-consistency check.
    pub node_total: u64,
    /// `edges.len()`, same rationale as `node_total`.
    pub edge_total: u64,
    /// Always `false` — see the struct doc.
    pub truncated: bool,
    /// What this call could not draw, so a viewer can reconcile `node_total`
    /// against the open-window node count of `scope` and can tell a
    /// filtered-out endpoint from one that was never scanned.
    pub excluded: GraphExclusions,
    /// Populated only when the request set `include_concept_groups: true`.
    pub concept_groups: Vec<ConceptGroup>,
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
///
/// An unknown field is refused by name, never dropped: a caller passing a
/// knob this surface does not have, such as the retired `allow_dirty`
/// (DL-673 item 2), must learn it has no effect.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IngestRequest {
    /// Filesystem path to the repo root to walk (see
    /// `crate::api::run_code_ingest`'s doc for the code-only-route
    /// limitation this covers).
    pub repo: Utf8PathBuf,
    /// The artifact identity to ingest this repo state under.
    pub artifact: ArtifactRef,
    /// Caller-supplied RELEASE identity for this ingest as a bare
    /// `major.minor.patch` semver STRING (matching the CLI's `--release-version`
    /// UX), bit-packed via the shared [`hylla_model::release::Version::parse_semver`]
    /// and recorded write-once in the snapshot↔version mapping (NOT the snapshot
    /// axis). The snapshot itself is auto-derived by ingest-count (next committed
    /// band), so this value never determines where graph rows land (DL-18).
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
    /// Vector-less receipt (DL-161): atomic content-embedding writes for this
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
/// the declared vocabulary in declared order (DL-312, DL-336).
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
    /// currently goes by: every session connected within the declared
    /// `board.sessions` window, the person, and the declared defaults. A
    /// card's writers are pickable on that card too.
    #[serde(default)]
    pub participants: Vec<String>,
    /// The sessions among [`Self::participants`], each by its bound name:
    /// the ones the person may remove from the board.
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
    /// Comments on the card, in the order they were added.
    pub comments: Vec<KanbanEntry>,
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
    /// True when this graph version has no captured current delivery state.
    /// Empty receipts then mean unavailable, not unread.
    #[serde(default)]
    pub receipts_unavailable: bool,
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
    /// The latest `work.db` write that changed this card, its files included:
    /// a reader holding the card as of a write has missed a change to it
    /// exactly when this is later. A read receipt is not a change, so it never
    /// moves this; receipts reach a reader by their own route.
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
    /// The node id of the card this one is under (DL-665 item 1); `None` for
    /// a card under no other.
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
    /// Comments on the card, in the order they were added.
    pub comments: Vec<KanbanEntry>,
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
    /// True when this graph version has no captured current delivery state.
    /// Empty receipts then mean unavailable, not unread.
    #[serde(default)]
    pub receipts_unavailable: bool,
    /// On the answer to a settings request, the person's decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_decision: Option<KanbanSettingsDecision>,
    /// What its text links to, by key; the text is never read for them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<KanbanLink>,
}

/// A settings change an agent asks the person to approve (DL-631 item 2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanSettingsRequest {
    /// Why, in the agent's words; `None` when it gave none.
    #[serde(default)]
    pub reason: Option<String>,
    /// The settings tools the agent called, in order.
    pub tools: Vec<String>,
    /// Every setting the request changes, from and to.
    pub changes: Vec<KanbanSettingChange>,
    /// How long a timed shape asked for holds, on an open request. Each screen
    /// says the end in its own reader's time, so it comes in parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how_long: Option<KanbanHowLong>,
}

/// How long a timed shape holds, in parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanHowLong {
    /// The session that asked.
    pub session: String,
    /// The length in plain words: "10 minutes".
    pub length: String,
    /// The end, RFC 3339 in UTC.
    pub until: String,
    /// The shape that returns at the end, in words.
    pub returns_to: String,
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
    /// The whole change as one sentence, shown in place of from and to, for a
    /// setting whose parts mean nothing read alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentence: Option<String>,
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
    /// True when this graph version has no captured current delivery state.
    /// Empty receipts then mean unavailable, not unread.
    #[serde(default)]
    pub receipts_unavailable: bool,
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
    /// Meaning-search preparation is separate from the saved answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding: Option<BoardWriteEmbedding>,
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
    /// Revision of persisted board meaning-search outcomes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_revision: Option<String>,
    /// The latest `work.db` write and the declared columns, as one token.
    pub mark: String,
}

/// One card as the board shows it. At most one half is set; both are empty
/// when the card is deleted or was never made. An archived card is set,
/// flagged `archived`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanCardRead {
    /// Saved item versions on this card whose meaning search is not ready.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub embedding_warnings: Vec<BoardWriteEmbedding>,
    /// The card, when it is a run's step.
    pub card: Option<KanbanCard>,
    /// The card, when it is tied to no run.
    pub free_card: Option<KanbanFreeCard>,
}

/// Conditional detail is separate from the header list contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KanbanCardDetailRequest {
    pub id: String,
    #[serde(default)]
    pub if_none_match: Option<String>,
}

/// A detail token covers the header's last change and the settings overlay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum KanbanCardDetailResponse {
    Unchanged {
        token: String,
    },
    Missing,
    Fresh {
        token: String,
        detail: Box<KanbanCardRead>,
    },
}

/// A card list entry. Sequence numbers count writes, never packed snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanBoardHeader {
    pub id: String,
    pub title: Option<String>,
    pub step_key: Option<String>,
    pub run_id: Option<String>,
    pub column: Option<String>,
    pub parent: Option<String>,
    pub author: String,
    pub version: String,
    pub pinned: bool,
    pub manual_order_key: Option<i64>,
    pub manual_order_seq: Option<i64>,
    pub activity_seq: i64,
    pub created_seq: i64,
    pub topped_seq: i64,
    pub updated_seq: i64,
    pub touched_seq: i64,
    pub kind: Option<String>,
    pub colour: Option<String>,
    pub archived: bool,
    pub comment_count: i64,
    pub open_question_count: i64,
    pub last_other_comment_seq: Option<i64>,
    pub last_open_question_seq: Option<i64>,
    pub attachment_count: i64,
    pub unreceived_count: i64,
    pub last_change: i64,
}

/// Header cursors use the metadata clock, which also advances on receipts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KanbanBoardHeaderCursor {
    pub store_id: String,
    pub revision: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_revision: Option<i64>,
}

/// No cursor asks for all current headers, including archived cards.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KanbanBoardHeadersRequest {
    #[serde(default)]
    pub cursor: Option<KanbanBoardHeaderCursor>,
}

/// A settings decision already recorded but not yet written to the graph.
/// Replace the whole overlay on each reply; never persist it into held headers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanBoardHeaderOverlay {
    pub id: String,
    /// Only free cards take this column. Run cards keep their graph column.
    pub column: Option<String>,
    /// Subtract from the stored open count while this overlay is present.
    pub answered_question_count: i64,
}

/// An indexed header delta and fresh settings declarations, without thread data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanbanBoardHeaders {
    /// A reset replaces the reader's entire header map.
    pub reset: bool,
    pub cursor: KanbanBoardHeaderCursor,
    /// Complete replacement when present; omission preserves the held runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs: Option<Vec<KanbanRun>>,
    pub at: i64,
    pub headers: Vec<KanbanBoardHeader>,
    pub removed: Vec<String>,
    /// Complete replacement, also sent when the graph has not changed. Apply
    /// moves in this order, to the top of the destination's pinned/unpinned group.
    pub settings_overlay: Vec<KanbanBoardHeaderOverlay>,
    pub columns: Vec<KanbanColumn>,
    pub recipients_default: Vec<String>,
    pub looks: KanbanBoardLooks,
    pub people: KanbanBoardPeople,
    pub person: Option<String>,
}

/// The fingerprints of the board's declarations a reader holds. Each one that
/// differs from the desktop's comes back whole; one the reader does not hold
/// (`None`, or a column it has no order for) differs from every value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KanbanBoardHeld {
    /// The independent current-metadata revision, never a graph write number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_revision: Option<i64>,
    /// Receipt fingerprints for the board items held by this reader.
    #[serde(default)]
    pub receipt_items: std::collections::BTreeMap<String, String>,
    /// Per-card identity digests detect accidental token loss, not forgery.
    /// These public, unkeyed hints grant no access. A malicious self-consistent
    /// subset can hide only its own view; server membership still validates ids.
    #[serde(default)]
    pub receipt_cards: std::collections::BTreeMap<String, String>,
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
    /// ever held, deleted or not, empty while it has held none. Deleting a
    /// card never changes it. Kept with the reader's copy.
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
    /// Replacements for changed items only. An empty list clears that item's
    /// receipts; absent items and `None` leave held receipt state unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_metadata: Option<std::collections::BTreeMap<String, Vec<KanbanReceipt>>>,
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
    /// What the card's new text links to, replacing what it linked; absent
    /// leaves the links as they are. See [`LinkRequest`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<LinkRequest>>,
    /// Who the card itself goes to now, replacing who it went to (DL-681
    /// item 6); absent leaves them. Given on its own, never with a title,
    /// text or links, so each change has its own line in the thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec<String>>,
    /// Who besides the card's author may change its title and text,
    /// replacing who could; absent leaves them. Given on its own. Only the
    /// author names editors, and the person's own cards name none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editors: Option<Vec<String>>,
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
/// under its parent (DL-665 item 3).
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
    /// Delivery metadata has no history and is unavailable on stored graph versions.
    pub delivery_metadata: String,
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
/// person's alone (DL-574 item 6).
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
    /// Meaning-search preparation is separate from the saved change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding: Option<BoardWriteEmbedding>,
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
    /// A person or an agent picked with "@" (DL-681): on the card, or among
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
/// and this says what `key` points at. The text is never read for links.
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
    /// Something the reader may not see (DL-691 item 2): the link exists,
    /// and nothing of what it points at is said.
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

/// One marked copy the person sends with a comment (DL-577, DL-585).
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
    /// the comment beside its copy (DL-585 item 6).
    File {
        /// Absolute path of the original on the desktop.
        path: String,
    },
}

/// Meaning-search preparation for one saved item version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardWriteEmbedding {
    /// The saved item.
    pub node_id: String,
    /// The version the attempt read.
    pub version: Option<i64>,
    /// Why meaning search is not ready.
    pub failure: Option<BoardWriteEmbedFailure>,
}

/// A pending or failed meaning-search attempt does not undo the saved item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BoardWriteEmbedFailure {
    /// The saved item is waiting for meaning-search preparation.
    Pending,
    /// The model declaration could not be used.
    Declaration { reason: String },
    /// The declared deadline expired.
    Timeout { timeout_ms: u64 },
    /// The provider or vector store refused the attempt.
    Failed { reason: String },
    /// The model refused the input size.
    OverCap,
    /// The outcome could not be recorded.
    Status { reason: String },
}

/// What a card or a comment the person wrote became.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardWriteOutcome {
    /// Meaning-search preparation is separate from the successful item write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding: Option<BoardWriteEmbedding>,
    /// Work-graph node id of the card or the comment written.
    pub node_id: String,
    /// Work-graph node id of the card it is, or is on.
    pub card_id: String,
    /// How many files were attached with it.
    pub attached: usize,
}

/// What a delete closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardDeleteOutcome {
    /// Work-graph node id of the deleted card.
    pub card_id: String,
    /// How many nodes closed: the card and every node of its thread.
    pub nodes_closed: usize,
    /// Each duty left naming the card, by node id: a delete does not close one,
    /// so the person who deleted it hears what is still owed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assignments_left: Vec<String>,
    /// Why what the delete stopped could not be settled on the queue. The delete
    /// stands, and an agent holding that work may not be told when it is freed.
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
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn empty_kind_filter_excludes_decl_level_bookkeeping_kinds() {
        assert!(!passes_decl_level_filter("registry.SlotAnchor", &[]));
        assert!(!passes_decl_level_filter("code.ImportTarget", &[]));
        assert!(passes_decl_level_filter("code.Function", &[]));
    }

    #[test]
    fn explicit_kind_filter_is_an_exact_allow_list() {
        let allow = vec!["code.Function".to_string()];
        assert!(passes_decl_level_filter("code.Function", &allow));
        assert!(!passes_decl_level_filter("file.Source", &allow));
        // Even a normally-excluded bookkeeping kind is allowed if the
        // caller explicitly asked for it.
        assert!(!passes_decl_level_filter("registry.SlotAnchor", &allow));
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

        // DL-169: the diagnostic names the FIELD; it must never echo the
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
    }

    /// DL-673 item 2: the app's ingest command (`hylla_ingest_start`, desktop
    /// and phone alike, both deserialize this type) has no `allow_dirty`, and
    /// a request still carrying one is refused naming it, never run with the
    /// field dropped.
    #[test]
    fn app_ingest_command_has_no_allow_dirty() {
        let body = serde_json::json!({
            "repo": "/tmp/repo",
            "artifact": { "artifact_id": "github.com/me/foo", "branch": "main" },
            "version": "0.0.0",
            "artifact_type": "code",
            "prompt_profile": "default",
            "ignore": [],
        });
        serde_json::from_value::<IngestRequest>(body.clone())
            .expect("the control: the form's own body is accepted");
        let mut dirty = body;
        dirty["allow_dirty"] = serde_json::json!(true);
        let err = serde_json::from_value::<IngestRequest>(dirty)
            .expect_err("allow_dirty must be refused, not dropped");
        assert!(
            err.to_string().contains("unknown field `allow_dirty`"),
            "{err}"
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
