/**
 * Wire types for the Hylla FE seam — a byte-exact TS mirror of the Rust DTOs
 * both transports carry (`crates/hylla-fe-api/src/dto.rs`, `hylla-model`,
 * `hylla-storage`, `hylla-search`). WHY hand-mirrored rather than codegen: one
 * seam, hot path, and the serde tagging rules (external-tagged `Scope`,
 * `snake_case`/`SCREAMING_SNAKE_CASE` enums, transparent newtypes) are load-
 * bearing — a drift here silently corrupts every graph read. Each type notes
 * its Rust source + serde shape so a reviewer can diff against bytes.
 *
 * Serde encoding facts locked here:
 * - Newtype tuple structs serialize TRANSPARENTLY: `NodeId(SmolStr)` → string,
 *   `Cursor(SmolStr)` → string, `Snapshot(i64)` → number.
 * - `Option<T>` → `T | null`; `Vec<T>` → `T[]`; `BTreeMap<String,u64>` →
 *   `Record<string, number>`; `OffsetDateTime` → RFC3339 string.
 * - `#[serde(flatten)]` spreads the inner struct's fields into the outer object.
 */

/** Opaque adapter continuation token — `hylla_model::Cursor` (transparent). */
export type Cursor = string;

/** Stable hierarchical node id — `hylla_model::NodeId` (transparent string). */
export type NodeId = string;

/**
 * Packed snapshot / release ordinal — `hylla_model::Snapshot(i64)`, transparent
 * `number`. Band·SCALE(1e6)+working-seq; JS numbers hold this exactly for any
 * realistic band count (< 2^53).
 */
export type Snapshot = number;

/**
 * `(artifact_id, branch)` identity-triple key — `hylla_model::ArtifactRef`.
 * Both non-empty (Rust rejects empty at construction); the FE must not send "".
 */
export interface ArtifactRef {
  artifact_id: string;
  branch: string;
}

/**
 * Where a node/edge lives — `hylla_model::Scope`, EXTERNALLY tagged: the
 * `Artifact` variant is `{ "Artifact": ArtifactRef }`, the unit `Corpus`
 * variant is the bare string `"Corpus"`. This exact shape is what every
 * scope-bearing request body/arg serializes to on the wire.
 */
export type Scope = { Artifact: ArtifactRef } | "Corpus";

/** Structural edge-table family — `hylla_model::EdgeFamily` (serde `snake_case`). */
export type EdgeFamily = "contains" | "depends_on" | "defines_value_of";

/** Edge sourcing trust bucket — `hylla_model::ConfidenceTier` (SCREAMING_SNAKE_CASE). */
export type ConfidenceTier = "EXTRACTED" | "INFERRED" | "AMBIGUOUS";

/** Enriched/ineligible marker — `hylla_model::EnrichmentStatus` (serde `snake_case`). */
export type EnrichmentStatus = "enriched" | "enrichment_ineligible";

/**
 * Half-open snapshot lineage window — `hylla_model::SnapshotWindow`.
 * `version_end === null` ⇒ this row is HEAD (still current).
 */
export interface SnapshotWindow {
  version_start: Snapshot;
  version_end: Snapshot | null;
}

/**
 * Byte-range + drift-hash bundle every Tier-1 node carries —
 * `hylla_model::Locator`. Byte offsets authoritative; line/col derived. The
 * three hashes are canonical `{:016x}` xxHash64 strings.
 */
export interface Locator {
  file_path: string;
  start_byte: number;
  end_byte: number;
  start_line: number;
  start_col: number;
  end_line: number;
  end_col: number;
  region_hash: string;
  file_raw_hash: string;
  file_norm_hash: string;
}

/** Flat enrichment predicates on an enriched/ineligible node — `hylla_model::Enrichment`. */
export interface Enrichment {
  algo_provenance: string;
  algo_version: string;
  review_due: boolean;
  /** RFC3339 UTC, or `null` if never reviewed (`Option<OffsetDateTime>`). */
  last_reviewed_at: string | null;
  review_pass: number;
  status: EnrichmentStatus;
  /** Grounded summary prose; empty string for an ineligible node. */
  summary: string;
}

/** Identity + kind + locator shape — `hylla_model::NodeCore`. */
export interface NodeCore {
  id: NodeId;
  scope: Scope;
  kind: string;
  name: string;
  /** `null` for non-byte-addressable content (PDF/EPUB pages). */
  locator: Locator | null;
  /** Raw text for content not reconstructible from a locator; else `null`. */
  content: string | null;
}

/** Full graph node — `hylla_model::Node`. `enrichment` `null` pre-enrichment. */
export interface Node {
  core: NodeCore;
  version: SnapshotWindow;
  enrichment: Enrichment | null;
}

/**
 * A `graph_view` node — `hylla_fe_api::GraphNode`. Rust `#[serde(flatten)]`s
 * `Node`, so its `core`/`version`/`enrichment` fields sit alongside
 * `has_children` in ONE object (NOT nested under `node`).
 */
export interface GraphNode extends Node {
  /** True iff a returned `contains` edge originates at this node (fold affordance). */
  has_children: boolean;
}

/** Directed provenance-carrying relationship — `hylla_model::Edge`. */
export interface Edge {
  from: NodeId;
  to: NodeId;
  edge_family: EdgeFamily;
  /** Dependency verb; `Some` iff `edge_family === "depends_on"`, else `null`. */
  relation_kind: string | null;
  scope: Scope;
  algo_provenance: string;
  confidence: number;
  confidence_tier: ConfidenceTier;
  version: SnapshotWindow;
}

/** One concept group — `hylla_search::analytics::Community`. */
export interface Community {
  concept_id: NodeId;
  slug: string;
  summary: string;
  members: NodeId[];
}

/**
 * `graph_view` request — `hylla_fe_api::GraphViewQuery`. `kinds: []` = decl-
 * level default (everything but bookkeeping kinds); `include_communities`
 * off by default (a second full scan).
 */
export interface GraphViewQuery {
  scope: Scope;
  kinds: string[];
  include_communities: boolean;
}

/**
 * `graph_view` result — `hylla_fe_api::GraphView`. `node_total`/`edge_total`
 * are TRUE drained counts (`truncated` always `false`; this call never bounds
 * its own read, SPEC §1.1.22 NO SILENT CAPS).
 */
export interface GraphView {
  nodes: GraphNode[];
  edges: Edge[];
  node_total: number;
  edge_total: number;
  truncated: boolean;
  communities: Community[];
}

/** Node inspector envelope — `hylla_fe_api::NodeDetail` (both edge sets drained). */
export interface NodeDetail {
  node: Node;
  incoming: Edge[];
  outgoing: Edge[];
}

/**
 * Search request — `hylla_model::SearchQuery`. `fields`/facets are first-class
 * (not folded into `query`) so a caller expresses "imports of X, lang Y, kind Z"
 * without tokenizer heuristics. `scope: null` = no scope filter.
 */
export interface SearchQuery {
  query: string;
  fields: string[];
  imports: string | null;
  language: string | null;
  kind: string | null;
  scope: Scope | null;
  after: Cursor | null;
}

/** One search result — `hylla_model::SearchHit`. `score` scale is adapter-defined. */
export interface SearchHit {
  id: NodeId;
  kind: string;
  name: string;
  language: string | null;
  score: number;
}

/**
 * One bounded page — `hylla_model::Page<T>`. `truncated` is the explicit
 * non-silent cut signal; follow `next_cursor` to resume (SPEC §1.1.22).
 */
export interface Page<T> {
  items: T[];
  next_cursor: Cursor | null;
  truncated: boolean;
}

/**
 * Cheap O(1) live-growth marker — `hylla_storage::GraphHead`. A GROWTH token,
 * NOT a general change token: identical `GraphHead` ⇒ no growth, NEVER ⇒
 * "nothing changed" (in-place enrichment is invisible here). `max_snapshot`
 * is `0` for an empty scope.
 */
export interface GraphHead {
  node_count: number;
  edge_count: number;
  max_snapshot: Snapshot;
}

/** Whole-scope aggregate counts — `hylla_search::analytics::GraphStats`. */
export interface GraphStats {
  node_count: number;
  edge_count: number;
  /** Node count per structural kind (e.g. `"code.Function": 42`). */
  nodes_by_kind: Record<string, number>;
  /** Edge count per relation label. */
  edges_by_kind: Record<string, number>;
  /** Edge count per `ConfidenceTier` wire label. */
  edges_by_confidence_tier: Record<string, number>;
}

/** Storage bookkeeping for one artifact — `hylla_storage::ArtifactMeta`. */
export interface ArtifactMeta {
  display_name: string;
  latest_version: Snapshot;
}

/** One artifact-picker row — `hylla_fe_api::ArtifactSummary`. */
export interface ArtifactSummary {
  artifact: ArtifactRef;
  meta: ArtifactMeta;
}

/**
 * Sync ingest request — `hylla_fe_api::IngestRequest`. `version` is a bare
 * `major.minor.patch` semver STRING (matches the CLI's `--release-version`);
 * it records the release identity, never where graph rows land (DL-18).
 */
export interface IngestRequest {
  repo: string;
  artifact: ArtifactRef;
  version: string;
}

/** Terminal counts from one completed ingest — `hylla_fe_api::IngestSummary`. */
export interface IngestSummary {
  files_walked: number;
  files_ingested: number;
  files_skipped: number;
  nodes_written: number;
  edges_written: number;
  windows_closed: number;
}

/** Bottom-up summary coverage for one artifact — `hylla_fe_api::EnrichmentCoverage`. */
export interface EnrichmentCoverage {
  total_nodes: number;
  summarized_nodes: number;
  /** `summarized_nodes / total_nodes`, or `0` for an empty scope. */
  coverage_ratio: number;
}

/**
 * Trust-path classification — mirrors `hylla_settings::TrustKind` on-disk tokens
 * (`Dir`→`"dir"`, `Repo`→`"repo"`). Coverage-identical; the split is UX metadata.
 *
 * WIRE-SHAPE CAVEAT: the trust HTTP routes (D2) / Tauri commands (T4a) are not
 * landed yet; `hylla_settings::TrustKind` derives no `Serialize`. These tokens
 * are the ratified on-disk spelling and the expected wire form, pending D2/T4a.
 */
export type TrustKind = "dir" | "repo";

/**
 * Trust lookup outcome / recordable decision — `hylla_settings::TrustDecision`
 * on-disk tokens (`"trusted"`/`"denied"`) plus the lookup-only `"unknown"`
 * sentinel ("no covering ancestor — refuse / ask a human"; NEVER storable).
 */
export type TrustDecision = "trusted" | "denied" | "unknown";

/**
 * The STORABLE subset of {@link TrustDecision} — `"trusted"`/`"denied"` only.
 * `"unknown"` is the lookup-only sentinel (no covering ancestor) and is NEVER a
 * recordable value, so the write path (`trustSet`) takes this narrower union to
 * fail-loud at COMPILE time rather than relying on the backend to reject it.
 */
export type StorableTrustDecision = Exclude<TrustDecision, "unknown">;

/**
 * One `trusted_paths` row — `hylla_settings::TrustedPath`. `path` is canonical-
 * absolute; `decision` is only ever `"trusted"`/`"denied"` (never `"unknown"`).
 * See {@link TrustKind} for the D2/T4a wire-shape caveat.
 */
export interface TrustedPath {
  path: string;
  kind: TrustKind;
  decision: StorableTrustDecision;
  /** RFC3339 UTC recording timestamp. */
  decided_at: string;
}
