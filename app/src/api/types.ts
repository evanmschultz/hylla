/**
 * Wire types mirroring `crates/hylla-fe-api/src/dto.rs` and the
 * `hylla-model`/`hylla-search` types it re-exports over JSON. Kept as thin
 * TypeScript mirrors of the Rust `Serialize`/`Deserialize` shapes rather
 * than re-deriving structure ad hoc at each call site.
 */

export interface ArtifactRef {
  artifact_id: string;
  branch: string;
}

export interface ArtifactMeta {
  display_name: string;
  /** `hylla_model::Version` is a newtype over `i64`; serde serializes it
   * transparently as a bare number. */
  latest_version: number;
}

export interface ArtifactSummary {
  artifact: ArtifactRef;
  meta: ArtifactMeta;
}

export type Scope = { Artifact: ArtifactRef } | "Corpus";

export interface SearchQuery {
  query: string;
  fields: string[];
  imports: string | null;
  language: string | null;
  scope: Scope | null;
}

export interface SearchHit {
  id: string;
  kind: string;
  name: string;
  language: string | null;
  score: number;
}

export interface Page<T> {
  items: T[];
  next_cursor: string | null;
  truncated: boolean;
}

/** The `{"error": "<message>"}` body shape every non-2xx devserver
 * response uses (see `hylla_fe_api::api`'s `IntoResponse for FeError`). */
export interface ApiErrorBody {
  error: string;
}

/**
 * Wire types for `hylla_fe_api::FeApi::graph_view`, mirroring
 * `crates/hylla-fe-api/src/dto.rs`'s `GraphView`/`GraphNode` and the
 * `hylla-model`/`hylla-search` shapes they embed. `hylla_model::NodeId` and
 * `hylla_model::Version` are both single-field newtypes serde serializes
 * transparently, so both are plain `string`/`number` here.
 */

/** `hylla_model::Locator` — byte-range + hash bundle; only present for
 * byte-addressable (code) nodes. */
export interface GraphLocator {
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

/** `hylla_model::NodeCore`. */
export interface GraphNodeCore {
  id: string;
  scope: Scope;
  kind: string;
  name: string;
  locator: GraphLocator | null;
}

/** `hylla_model::VersionWindow`. */
export interface GraphVersionWindow {
  version_start: number;
  version_end: number | null;
}

/** One `hylla_fe_api::dto::GraphNode` row: `#[serde(flatten)]` on the
 * embedded `hylla_model::Node` puts `core`/`version`/`enrichment` at this
 * level, alongside the FE-only `has_children` folding affordance. */
export interface GraphNode {
  core: GraphNodeCore;
  version: GraphVersionWindow;
  enrichment: unknown | null;
  has_children: boolean;
}

export type ConfidenceTier = "EXTRACTED" | "INFERRED" | "AMBIGUOUS";

/** `hylla_model::Edge`. `edge_family` = structural discriminator
 * (`contains` / `depends_on` / `defines_value_of`); `relation_kind` = the
 * dependency verb, populated ONLY on `depends_on` rows, `null` otherwise. */
export interface GraphEdge {
  from: string;
  to: string;
  edge_family: string;
  relation_kind: string | null;
  scope: Scope;
  algo_provenance: string;
  confidence: number;
  confidence_tier: ConfidenceTier;
  version: GraphVersionWindow;
}

/** Human-facing relation label: mirrors Rust `Edge::label()` — the
 * `relation_kind` verb when present, else the `edge_family` token. */
export function edgeLabel(edge: GraphEdge): string {
  return edge.relation_kind ?? edge.edge_family;
}

/** `hylla_search::analytics::Community` — one concept group. */
export interface GraphCommunity {
  concept_id: string;
  slug: string;
  summary: string;
  members: string[];
}

/** `hylla_fe_api::dto::GraphViewQuery`. */
export interface GraphViewQuery {
  scope: Scope;
  kinds: string[];
  include_communities: boolean;
}

/** `hylla_fe_api::dto::GraphView`. */
export interface GraphView {
  nodes: GraphNode[];
  edges: GraphEdge[];
  node_total: number;
  edge_total: number;
  truncated: boolean;
  communities: GraphCommunity[];
}

/**
 * Wire types for `hylla_fe_api::FeApi`'s ingest + enrichment-coverage
 * surface, mirroring `crates/hylla-fe-api/src/dto.rs`.
 */

/** `hylla_fe_api::dto::IngestRequest`. */
export interface IngestRequest {
  repo: string;
  artifact: ArtifactRef;
  version: number;
}

/** `hylla_fe_api::dto::IngestRunId` — a single-field newtype, so serde
 * serializes it transparently as a bare JSON string. */
export type IngestRunId = string;

/** `hylla_fe_api::dto::IngestSummary`. */
export interface IngestSummary {
  files_walked: number;
  files_ingested: number;
  files_skipped: number;
  nodes_written: number;
  edges_written: number;
  windows_closed: number;
}

/**
 * `hylla_fe_api::dto::IngestStatus` — internally tagged on `state`
 * (`#[serde(tag = "state", rename_all = "snake_case")]`).
 *
 * NOTE: the devserver's `IngestStatus::Failed(String)` variant cannot
 * actually round-trip through `serde_json` (an internally-tagged enum
 * cannot merge a bare-string newtype payload with its tag field — verified
 * against the pinned serde/serde_json versions), so `ingest_events`
 * degrades to an EMPTY SSE `data:` payload for a failed run rather than a
 * `{"state":"failed",...}` object. `error` is kept optional here so a
 * caller that DOES receive a well-formed failed payload can still read it,
 * but `src/lib/events.ts` treats the empty-payload case as its own
 * unclassified-failure branch rather than assuming this shape parses.
 */
export type IngestStatus =
  | { state: "queued" }
  | { state: "running" }
  | ({ state: "completed" } & IngestSummary)
  | { state: "failed"; error?: string };

/** `hylla_fe_api::dto::EnrichmentCoverage`. */
export interface EnrichmentCoverage {
  total_nodes: number;
  summarized_nodes: number;
  coverage_ratio: number;
}
