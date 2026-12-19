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
 * `snapshot_end === null` ⇒ this row is HEAD (still current).
 */
export interface SnapshotWindow {
  snapshot_start: Snapshot;
  snapshot_end: Snapshot | null;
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
  /**
   * `true` when a structure-only ingest wrote this node: it has no summary
   * and no embedding. Absent on the wire otherwise.
   */
  structural_only?: boolean;
}

/** Full graph node — `hylla_model::Node`. `enrichment` `null` pre-enrichment. */
export interface Node {
  core: NodeCore;
  version: SnapshotWindow;
  enrichment: Enrichment | null;
}

/**
 * A `graph_view` node — `hylla_fe_api::GraphNode`, a SLIM flat wire projection
 * (NOT a `Node` superset; FE2A dropped the `#[serde(flatten)] node: Node`). WHY
 * flat+slim: `graph_view` returns EVERY node in scope (no cap), so
 * the per-node body carries only what a graph render needs — id/name/kind for the
 * label, `has_children` for the fold affordance, `enriched` for the summary
 * badge. The heavy detail (scope/locator/version/content/enrichment prose) is
 * deferred to the `node_detail` full-detail path ({@link NodeDetail}), fetched
 * lazily on select — this type is deliberately NOT `extends Node`.
 */
export interface GraphNode {
  /** Stable hierarchical node id — the render key + `node_detail` lookup arg. */
  id: NodeId;
  /** Display label — `NodeCore.name`. */
  name: string;
  /** Structural kind (e.g. `"code.Function"`) — drives icon/color. */
  kind: string;
  /** True iff a returned `contains` edge originates at this node (fold affordance). */
  has_children: boolean;
  /** True iff `Node.enrichment` was present — summary-badge marker (prose lives in `node_detail`). */
  enriched: boolean;
}

/**
 * A `graph_view` edge — `hylla_fe_api::GraphViewEdge`, a SLIM flat projection of
 * `hylla_model::Edge` (NOT the full {@link Edge}; FE2A). WHY slim: like
 * {@link GraphNode} every scope edge is returned uncapped, so the wire carries
 * only what layout/routing needs — endpoints + relation identity. Provenance
 * weight (scope/algo_provenance/confidence/confidence_tier/version) is deferred
 * to `node_detail`'s full {@link Edge} sets.
 */
export interface GraphViewEdge {
  from: NodeId;
  to: NodeId;
  edge_family: EdgeFamily;
  /** Dependency verb; `Some` iff `edge_family === "depends_on"`, else `null`. */
  relation_kind: string | null;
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

/**
 * One concept group — `hylla_search::analytics::ConceptGroup`: a concept node
 * plus every node with an `expresses` edge to it. Membership is whatever the
 * minting caller supplied, not anything detected from the graph, so members
 * may share NO edges at all. That is why this type vacated the network-science
 * name it once bore: that construct is detected from
 * topology ALONE, which `hylla_search::analytics::communities` does, separately.
 */
export interface ConceptGroup {
  concept_id: NodeId;
  slug: string;
  /**
   * The concept's grounded summary: the sentence its mint wrote, read from the
   * concept node. Never the slug. Empty only when `summary_missing` is set.
   */
  summary: string;
  /**
   * True when the concept has no grounded summary yet. The group is still
   * listed with its members; one unfinished concept never fails the read.
   */
  summary_missing: boolean;
  members: NodeId[];
}

/**
 * `graph_view` request — `hylla_fe_api::GraphViewQuery`. `kinds: []` = decl-
 * level default (everything but bookkeeping kinds and the background kinds,
 * packages and lock files); `include_concept_groups` off by default (a
 * second full scan).
 */
export interface GraphViewQuery {
  scope: Scope;
  kinds: string[];
  /** Draw the background kinds (package and lock file nodes) and their edges;
   * absent means off, as the core reads it. */
  include_packages?: boolean;
  include_concept_groups: boolean;
}

/**
 * What a `graph_view` call did NOT return — `hylla_fe_api::GraphExclusions`.
 * The kind filter is a REDUCTION, so a view that reported only what it drew
 * would understate the corpus by exactly this much (NO SILENT CAPS). Every count here is HEAD-only: a closed-window node is in neither
 * {@link GraphView.node_total} nor {@link nodes}.
 */
export interface GraphExclusions {
  /** Nodes dropped by the kind filter, the background nodes (package and lock
   * file nodes) the default leaves out among them. `node_total + nodes`
   * equals the open-window node count of the requested scope. */
  nodes: number;
  /** The same total split by node kind — the filter's own accounting. */
  nodes_by_kind: Record<string, number>;
  /** Undrawable edges whose every missing endpoint this call's kind filter
   * dropped — widening `kinds` would restore them. */
  edges_dangling_filtered: number;
  /** Undrawable edges with an endpoint this call never scanned: out of scope,
   * on a closed window, or an id no node carries. Widening `kinds` would NOT
   * restore these, which is why they are a separate bucket. */
  edges_dangling_unresolved: number;
  /** Edges to or from a background node (a package or lock file node) the
   * default leaves out: not in `edges` nor `edge_total`. Asking for
   * packages brings them back. */
  edges_left_out: number;
}

/**
 * `graph_view` result — `hylla_fe_api::GraphView`. `node_total`/`edge_total`
 * are TRUE drained counts (`truncated` always `false`; this call never bounds
 * its own read, NO SILENT CAPS).
 */
export interface GraphView {
  nodes: GraphNode[];
  edges: GraphViewEdge[];
  node_total: number;
  edge_total: number;
  truncated: boolean;
  /** What the kind filter left out — see {@link GraphExclusions}. */
  excluded: GraphExclusions;
  concept_groups: ConceptGroup[];
}

/** Node inspector envelope — `hylla_fe_api::NodeDetail` (both edge sets drained). */
export interface NodeDetail {
  node: Node;
  incoming: Edge[];
  outgoing: Edge[];
}

/** Which way a step goes — `hylla_search::analytics::StepDirection` (serde `snake_case`). */
export type StepDirection = "up" | "down";

/**
 * Which edges a step follows — `hylla_search::analytics::StepRelation`
 * (serde `snake_case`): `contains` gives parents up and children down,
 * `depends` gives dependents up and dependencies down by the dependency verbs
 * only; the other `depends_on` verbs are counted in `left_out_verbs`.
 */
export type StepRelation = "contains" | "depends";

/**
 * One step's request — `hylla_search::analytics::StepRequest`. The core
 * refuses an unknown key, so a misspelt one never reads as its default.
 */
export interface StepRequest {
  starts: NodeId[];
  direction: StepDirection;
  relation: StepRelation;
  /** Show package and lock file nodes; left out, they are only counted. */
  include_packages?: boolean;
  /**
   * Edge rows a page holds; left out, the core's default. Zero is refused; a
   * larger limit than the core's maximum is clamped to it.
   */
  limit?: number;
  /** The `next_cursor` of the previous page of this same request. */
  after?: Cursor;
}

/** A `graphStep` request — `hylla_fe_api::GraphStepQuery`. */
export interface GraphStepQuery {
  scope: Scope;
  request: StepRequest;
}

/** One node a step reached — `hylla_search::analytics::StepItem`. */
export interface GraphStepItem {
  /** The start this edge belongs to. */
  start: NodeId;
  id: NodeId;
  kind: string;
  name: string;
  family: EdgeFamily;
  /** The dependency verb; null off `depends_on`. */
  verb: string | null;
}

/**
 * An edge whose far end has no node row — `hylla_search::analytics::MissingEnd`:
 * a link end ingest wrote no node for.
 */
export interface GraphStepMissingEnd {
  start: NodeId;
  id: NodeId;
  family: EdgeFamily;
  verb: string | null;
}

/** A verb a `depends` step leaves out — `hylla_search::analytics::LeftOutVerb`. */
export interface GraphStepLeftOutVerb {
  verb: string;
  edges: number;
}

/** One page of a step — `hylla_search::analytics::GraphStep`. */
export interface GraphStep {
  items: GraphStepItem[];
  missing_ends: GraphStepMissingEnd[];
  /** Edges on this page to a package or lock file node the request left out. */
  left_out: number;
  /**
   * The `depends_on` edges of the starts a `depends` step does not follow,
   * by verb; on the first page only.
   */
  left_out_verbs: GraphStepLeftOutVerb[];
  /** Starts with no node row; on the first page only. */
  missing_starts: NodeId[];
  limit: number;
  /** Pass as `after` for the next page; null on the last page. */
  next_cursor: Cursor | null;
  truncated: boolean;
}

/** Why a node has no source on this machine — `hylla_search::analytics::NoSourceReason`. */
export type NoSourceReason =
  | "no_locator"
  | "no_root"
  | "outside_root"
  | "unreachable_path";

/**
 * Where one node's source is on this machine — `hylla_search::analytics::NodeSource`.
 * The core joins the artifact's checkout to the node's path; a client opens
 * the path it is given and builds none.
 */
export type NodeSource =
  | {
      kind: "found";
      absolute_path: string;
      /** First line of the node, 1-based. */
      start_line: number;
      /** Last line of the node, 1-based. */
      end_line: number;
    }
  | { kind: "no_source"; reason: NoSourceReason };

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
  /**
   * `keyword` (the default when omitted), `vector` or `mixed`, as the
   * board's search names them, or the older `{ k }` for vector — the API's
   * `hylla_fe_api::SearchMode`. Vector and mixed take `k` beside it.
   */
  mode?: SearchMode;
  /** Hits a vector or mixed search returns; refused by keyword search. */
  k?: number;
}

/** A search's mode — `hylla_fe_api::SearchMode`. */
export type SearchMode = "keyword" | "vector" | "mixed" | { k: number };

/** One reason a mixed hit was found — `hylla_search::MatchReason`. */
export interface MatchReason {
  /** Which half found it, as the board's mixed search says it. */
  via: "keyword" | "vector";
  /** That half's score for the hit. */
  score: number;
}

/** One search result — `hylla_model::SearchHit`. `score` scale is adapter-defined. */
export interface SearchHit {
  id: NodeId;
  kind: string;
  name: string;
  language: string | null;
  score: number;
  /** Mixed mode: which half found it, one reason each. Absent otherwise. */
  reasons?: MatchReason[];
}

/**
 * Why a search answer is limited — `hylla_search::Limited`. Set when vector
 * or mixed mode could not run its meaning search: the hits are then keyword
 * hits.
 */
export interface SearchLimited {
  reason: "meaning-search-failed";
  /** The kind of the cause — `hylla_search::LimitedKind`. */
  kind: "model-unreachable" | "declaration-broken" | "no-vectors";
  /** The cause, in words. */
  cause: string;
  /** One sentence a person reads: what failed, why, what the hits are, and
   * the count when there is one. */
  message: string;
  /** How many nodes have no vector to search by, where the store counts it. */
  not_embedded_yet?: number;
}

/**
 * One search answer — `hylla_fe_api::SearchAnswer`: a page of hits, and the
 * mark when its meaning search could not run.
 */
export interface SearchAnswer extends Page<SearchHit> {
  limited?: SearchLimited;
}

/**
 * One bounded page — `hylla_model::Page<T>`. `truncated` is the explicit
 * non-silent cut signal; follow `next_cursor` to resume.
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
  /**
   * `true` when the latest ingest was structure-only: no summaries and no
   * embeddings anywhere in it. Absent on the wire otherwise.
   */
  structural_only?: boolean;
}

/** One artifact-picker row — `hylla_fe_api::ArtifactSummary`. */
export interface ArtifactSummary {
  artifact: ArtifactRef;
  meta: ArtifactMeta;
}

/**
 * Sync ingest request — `hylla_fe_api::IngestRequest`. `version` is a bare
 * `major.minor.patch` semver STRING (matches the CLI's `--release-version`);
 * it records the release identity, never where graph rows land.
 */
export interface IngestRequest {
  repo: string;
  /**
   * The artifact id to store under. Left out, the core reads the
   * repository's id from the checkout's git origin, and refuses a folder
   * with no usable git origin. The branch is always the one the checkout
   * has checked out; no field names it.
   */
  artifact?: { artifact_id?: string };
  version: string;
  /** What the artifact is (`code`, `docs`, …). Required. */
  artifact_type: string;
  /** The prompt set, declared to serve `artifact_type`. Required. */
  prompt_profile: string;
  /** Gitignore-style patterns left out of THIS ingest. Not saved. */
  ignore?: string[];
}

/** One artifact type the form offers — `hylla_fe_api::ArtifactTypeChoice`. */
export interface ArtifactTypeChoice {
  name: string;
  description: string;
  covers: string[];
  /** The prompt set the user saved for this type; the form pre-fills it. */
  default_prompt_set: string | null;
}

/** One prompt set the form offers — `hylla_fe_api::PromptSetChoice`. */
export interface PromptSetChoice {
  name: string;
  description: string | null;
  /** Every type this set serves. */
  serves: string[];
}

/** What an ingest may declare — `hylla_fe_api::IngestChoices`. */
export interface IngestChoices {
  artifact_types: ArtifactTypeChoice[];
  prompt_sets: PromptSetChoice[];
  /** How long the app waits for one ingest, ms: the declared `ingest.wait`. */
  wait_timeout_ms: number;
}

/** Saves or clears the user's prompt set for one type. */
export interface IngestTypeDefaultRequest {
  artifact_type: string;
  prompt_set: string | null;
}

/** Terminal counts from one completed ingest — `hylla_fe_api::IngestSummary`. */
export interface IngestSummary {
  /** The artifact and branch the ingest stored under. */
  artifact: ArtifactRef;
  files_walked: number;
  files_ingested: number;
  files_skipped: number;
  nodes_written: number;
  edges_written: number;
  windows_closed: number;
  /**
   * Walked code languages whose nodes carry NO cross-file edges — no language
   * server served them, and nothing guessed one. Empty when every walked code
   * language was served.
   */
  unserved_languages: UnservedLanguage[];
  /**
   * Language servers this ingest queried that declare no ready signal. If one
   * answered while still loading, edges of its language are missing. Empty
   * when every queried server declared one.
   */
  servers_without_ready_signal: ServerWithoutReadySignal[];
  /** The ignore patterns this call declared. */
  ignore_patterns: string[];
  /** Files those patterns left out; not counted in `files_walked`. */
  files_ignored_by_call: number;
  /**
   * Files the main walk left out, each named: not read, or read another way.
   * The skip list's drops are here, under `skip_list`.
   */
  not_read: NotRead;
  /** The skip list applied; the files it dropped are in `not_read`. */
  skip_list: SkipListReport;
  /** Markdown links that wrote no `links-to` edge, and links whose heading was not found. */
  doc_links: DocLinkReport;
  /**
   * The plain-text split this ingest took: every text file Hylla has no
   * parser for, named, with the warning that the result is weaker. Null when
   * no file went that way.
   */
  plain_text: PlainTextReport | null;
}

/** Markdown link counts from one ingest — `hylla_ingest::DocLinkReport`. */
export interface DocLinkReport {
  /** Links to a file that is not in the artifact. */
  outside_artifact: number;
  /** Links with a scheme (`https:`, `mailto:`): no file of the artifact. */
  with_scheme: number;
  /** Links to the very block that holds them. */
  self_links: number;
  /** Links whose fragment names no heading; each still links its file. */
  anchor_misses: number;
}

/** The plain-text split one ingest took — `hylla_ingest::PlainTextReport`. */
export interface PlainTextReport {
  /** The warning, in words a reader acts on. */
  warning: string;
  /** The label every such node, and the artifact, carries. */
  label: string;
  /** Version of the splitting rule that cut them. */
  splitter_version: number;
  /** The size, in characters, they were cut at. */
  size_chars: number;
  /** Every file split this way, root-relative, in path order. */
  files: string[];
}

/** Why the main walk left a file out — `hylla_ingest::NotReadReason`. */
export type NotReadReason =
  | "never_ingested"
  | "key_or_certificate"
  | "skip_list"
  | "hidden"
  | "not_text"
  | "over_size_limit"
  | "build_surface"
  | "dependency_data";

/** Files under one top-level entry left out for one reason. */
export interface NotReadGroup {
  reason: NotReadReason;
  /** `vendor/` for a directory, the name for a file. */
  group: string;
  files: string[];
}

/** Every file one walk left out before routing — `hylla_ingest::NotRead`. */
export interface NotRead {
  groups: NotReadGroup[];
}

/** One declared skip list and the layer that set it — `hylla_ingest::skiplist::DeclaredList`. */
export interface DeclaredSkipList {
  literals: string[];
  /** `built-in default`, or `settings:ingest.skip` when a row changed it. */
  provenance: string;
}

/** `hylla_ingest::skiplist::SkipListReport`; `declared` is null only on an old report. */
export interface SkipListReport {
  declared: {
    filenames: DeclaredSkipList;
    dirs: DeclaredSkipList;
    extensions: DeclaredSkipList;
  } | null;
}

/** One walked code language no server reached — `hylla_fe_api::UnservedLanguage`. */
export interface UnservedLanguage {
  language: string;
  files: number;
}

/** One queried server with no ready signal — `hylla_fe_api::ServerWithoutReadySignal`. */
export interface ServerWithoutReadySignal {
  language: string;
  command: string;
}

/** Bottom-up summary coverage for one artifact — `hylla_fe_api::EnrichmentCoverage`. */
export interface EnrichmentCoverage {
  total_nodes: number;
  summarized_nodes: number;
  /** `summarized_nodes / total_nodes`, or `0` for an empty scope. */
  coverage_ratio: number;
}

/**
 * How a spawned harness parses its own stdout — `hylla_settings::OutputMode`
 * on-disk tokens (`Json`→`"json"`, `Jsonl`→`"jsonl"`, `Text`→`"text"`).
 * Validated fail-loud at the client seam, NEVER `as`-cast off a raw wire string.
 */
export type HarnessOutputMode = "json" | "jsonl" | "text";

/**
 * One seeded settings row that holds something other than what this release
 * ships — `hylla_settings::ShippedDifference`. `id` is `<set>/<key>`, the same
 * name the startup warning and `hylla settings reset` use. `yours` is
 * `{ unreadable: string }` for a row that fails to read.
 */
export interface ShippedDifference {
  id: string;
  set: string;
  key: string;
  yours: unknown;
  shipped: unknown;
}

/**
 * How a spawned harness authenticates — `hylla_settings::ApiAuthMode` on-disk
 * tokens. `"api_key"` ⇒ {@link HarnessProfile.api_key_env_var} names the env var
 * a run reads its key from; `"subscription"` ⇒ no key (harness OAuth); `"none"`
 * ⇒ no credential at all (a local endpoint the user declared as needing none).
 *
 * Rust catches a widened variant by failing to COMPILE; a wire token TS does not
 * know is just a string, so the client decoder is the only place that catches it.
 */
export type HarnessAuthMode = "subscription" | "api_key" | "none";

/**
 * One `harness_profiles` row on the wire — byte-mirror of `HarnessWire`
 * (devserver.rs) / `HarnessProfileWire` (src-tauri/settings_cmds.rs), itself the
 * full 12-field v11 `hylla_settings::HarnessProfile` tuple. Both
 * legs carry the IDENTICAL shape; enum fields are lowercase string tokens.
 *
 * SECURITY: `api_key_env_var` is the NAME of an env var, NEVER a
 * secret value — the value stays in the environment/keychain and never crosses
 * this seam. `updated_at` (Unix seconds) is OUTPUT-only: the backend restamps it
 * on every upsert, so an inbound value is ignored.
 */
export interface HarnessProfile {
  /** Primary key: profile name (`claude`, `codex`, `omp`, …). */
  name: string;
  /**
   * Full declared argument vector, `argv[0]` = program (calling an
   * agent is JUST running a CLI command). Crosses BOTH transports as a JSON
   * array and is NEVER joined/shell-split — a join+split round trip silently
   * tears any element containing a space (`crates/hylla-harness/src/profile.rs`).
   */
  argv: string[];
  /** Environment overrides (default `{}`). */
  env: Record<string, string>;
  /**
   * Variable NAMES the spawn passes from its environment, never values.
   * Required on every write: the upsert replaces the row, so leaving it out
   * would clear the pass-through (`PATH`, `HOME`) and break the next spawn.
   */
  env_names: string[];
  /** Working directory; `null` = per-run tmp dir, for isolation. */
  cwd: string | null;
  /** Config dir seeded with a clean MCP profile (defeats parent inherit). */
  config_dir: string;
  /** Optional MCP seed config (arbitrary JSON); `null` = no seed. */
  mcp_seed: unknown | null;
  /** stdout parse mode. */
  output_mode: HarnessOutputMode;
  /** Per-run timeout (ms); MUST be `> 0` (backend `CHECK` + typed guard). */
  timeout_ms: number;
  /** Authentication mode. */
  api_auth_mode: HarnessAuthMode;
  /** NAME of the env var holding the API key — NEVER the value; `null` unless `api_auth_mode` is `"api_key"`. */
  api_key_env_var: string | null;
  /** Override base URL for the API endpoint; `null` = harness default. */
  api_base_url: string | null;
  /** Last-write time as Unix epoch SECONDS — OUTPUT-only (backend restamps). */
  updated_at: number;
}

/**
 * One prompt-registry row on the wire — byte-mirror of devserver `PromptRow` /
 * src-tauri `PromptTemplateWire`, itself `hylla_settings::PromptTemplate`
 * Key = `(prompt_group, node_type, action)`; there is NO generic
 * fallback on read — a missing key fails loud, and one
 * group NEVER borrows another group's body.
 */
export interface PromptTemplate {
  /**
   * PROFILE half of the key: a user-named set chosen at ingest (`math-books`,
   * `rust-project`), with NO fixed vocabulary. `default` is the reserved group.
   */
  prompt_group: string;
  /** Node-TYPE half of the composite key (e.g. `function`, `module`). */
  node_type: string;
  /** ACTION half of the composite key (e.g. `summarize`, `enrich`). */
  action: string;
  /** Template body — round-tripped byte-exact (whitespace/fences preserved). */
  template: string;
  /** Last-write time as Unix epoch SECONDS — OUTPUT-only (backend restamps). */
  updated_at: number;
}

/**
 * A per-algo model-routing setting, PRE-normalization — byte-mirror of
 * `hylla_config::AlgoModelSetting`, the FE/orch-MCP WRITE-side
 * DTO. `model` is required; every other field is optional. The
 * backend `validate(algo_id)` gates the closed token domains + `> 0` caps BEFORE
 * any write, so an out-of-domain value fails loud (typed 4xx / IPC Err) with
 * nothing persisted — never coerced. Raw tokens (not narrowed unions) on
 * purpose: the FE forwards them verbatim and lets the backend own the SINGLE
 * validation domain, so read/write can never drift out of domain sync.
 */
export interface AlgoModelSetting {
  /** Provider-prefixed model id (required; blank = loud backend rejection). */
  model: string;
  /** Reasoning-effort token (`low|medium|high|xhigh|max`); omit when unset. */
  reasoning_effort?: string;
  /** Embedding input-token cap; MUST be `> 0` (backend fail-loud, no `0 = unlimited`). */
  max_input_tokens?: number;
  /**
   * Aggregate per-request token budget; MUST be `> 0` (backend fail-loud).
   * Distinct axis from {@link AlgoModelSetting.max_input_tokens}: that bounds ONE
   * item, this bounds a whole request. Absent stays absent — a value dropped here
   * silently falls the resolver back to the shipped definition.
   */
  max_batch_tokens?: number;
  /** Per-request item cap; MUST be `> 0` (backend fail-loud). */
  max_batch_items?: number;
  /** Per-request UTF-8 byte cap; MUST be `> 0` (backend fail-loud). */
  max_batch_bytes?: number;
  /** Vector-index dimensionality; MUST be `1..=u32::MAX` (backend fail-loud, fixed width). */
  embedding_dim?: number;
  /**
   * Send `dimensions = embedding_dim` on the embeddings request. Only
   * shortening-capable models accept it; `true` needs `embedding_dim`.
   */
  request_dimensions?: boolean;
  /** Tokenizer name for the pre-flight guard (embedding algos only). */
  tokenizer?: string;
  /** Over-cap fallback token (`resummarize|split|reject`). */
  fallback_policy?: string;
  /** Safety margin (tokens); MUST be `>= 0` (backend fail-loud; absent = no buffer). */
  margin?: number;
}

/**
 * One per-algo model setting on the wire — byte-mirror of `ModelSettingWire`
 * (src-tauri/settings_cmds.rs:431 / devserver.rs:975), keyed by `algo_id` at the
 * canonical `models.<algo_id>` settings row (S1). Both legs carry the IDENTICAL
 * shape. `updated_at` (Unix seconds) is OUTPUT-only: the backend stamps it on
 * upsert, so an inbound value is ignored. The Rust wire is `deny_unknown_fields`
 * — a typo'd/extra key fails loud on deserialize, so never widen this
 * without the matching backend field.
 */
export interface ModelSettingWire {
  /** Canonical algo id (`summary`, `concepts`, …) — the `models.<algo_id>` segment. */
  algo_id: string;
  /** The validated model-routing payload. */
  setting: AlgoModelSetting;
  /** Last-write time as Unix epoch SECONDS — OUTPUT-only (backend stamps). */
  updated_at: number;
}

/** One model's concept-link thresholds: scores from 0 to 1. */
export interface ModelThresholds {
  /** Lowest embedding similarity for a pair to reach the judge. */
  embed: number;
  /** Lowest judge confidence for a pair to be linked. */
  judge: number;
}

/**
 * The `concepts.analogy_policy` row — byte-mirror of
 * `hylla_config::ConceptAnalogyPolicy`. Stored whole; the backend refuses a
 * score outside 0 to 1, a blank model id, a zero budget or an unknown field,
 * and writes nothing.
 */
export interface ConceptAnalogyPolicy {
  /** Thresholds keyed by the exact model id. */
  thresholds: Record<string, ModelThresholds>;
  /** Most candidate pairs one submission may queue; 1 or more. */
  budget: number;
}

/**
 * One provider endpoint, PRE-normalization — byte-mirror of
 * `hylla_config::ProviderSetting`.
 *
 * THE SECRET RULE: {@link ProviderSetting.key_env_var} is a variable NAME and
 * there is no field a VALUE could live in. The backend screens the name before
 * serialization, so a pasted credential is a typed refusal with nothing
 * persisted; the value itself is read from the environment at spawn time.
 */
export interface ProviderSetting {
  /** OpenAI-compatible HTTP(S) endpoint (required). */
  base_url: string;
  /** `none` or `api_key` (required); anything else is a loud backend refusal. */
  auth_mode: string;
  /** NAME of the environment variable holding the key — never the key itself. */
  key_env_var?: string;
  /** Whole-request bound in ms; MUST be `> 0` (backend fail-loud, no unbounded request). */
  timeout_ms: number;
  /** Connection bound in ms; MUST be `> 0` (backend fail-loud). */
  connect_timeout_ms: number;
  /**
   * Structured-output constraint as the operator's own JSON TEXT. Hylla picks
   * no schema, so absence means nothing is constrained; a value that is not a
   * JSON object, or that carries a key, is a loud backend refusal.
   */
  response_format?: string;
}

/**
 * One provider endpoint on the wire, keyed by `provider_id` at the canonical
 * `providers.<provider_id>` settings row — the same pair of words the config
 * cascade reads. `updated_at` (Unix seconds) is OUTPUT-only. The Rust wire is
 * `deny_unknown_fields`, so never widen this without the matching backend field.
 */
export interface ProviderSettingWire {
  /** Canonical provider id (`openrouter`, `ollama`, …). */
  provider_id: string;
  /** The validated endpoint payload. */
  setting: ProviderSetting;
  /** Last-write time as Unix epoch SECONDS — OUTPUT-only (backend stamps). */
  updated_at: number;
  /**
   * OUTPUT-only. Set when the backend's screen refused a stored field: the
   * reason names the provider and the rule, and each `withheld` field is sent
   * empty (`base_url`, `auth_mode`) or absent (the others).
   */
  fault?: { reason: string; withheld: string[] };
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
 * The shared `{ decision }` envelope BOTH trust decision routes return
 * (`POST /trust_check`, `POST /trust_set` → `TrustDecisionResp`, devserver.rs).
 * `decision` is the RAW wire string — it is extracted + fail-loud-validated into
 * {@link TrustDecision} at the client seam, NEVER trusted as a pre-narrowed
 * union straight off the wire (an unexpected token = typed `decode` error).
 */
export interface TrustDecisionEnvelope {
  decision: string;
}

/**
 * One devserver `GET /trust_list` row — `TrustRow` (devserver.rs). All-string
 * classification fields + `decided_at` as Unix SECONDS (i64;
 * `t.decided_at.unix_timestamp()`). BACKEND-DRIFT CAVEAT (surfaced to orch): the
 * Tauri leg's `hylla_trust_list` returns a `{ items, truncated }` envelope with
 * `decided_at` as an RFC3339 STRING instead — the two backends are asymmetric;
 * the client normalizes both to {@link TrustListing} + Unix-seconds
 * {@link TrustedPath.decided_at} at the seam.
 */
export interface TrustRowWire {
  path: string;
  kind: string;
  decision: string;
  /** Unix epoch SECONDS (devserver `unix_timestamp()`). */
  decided_at: number;
}

/**
 * The Tauri `hylla_trust_list` envelope — `TrustListWire` (src-tauri/trust.rs);
 * carries the crate's explicit `truncated` flag (no silent cap).
 * `decided_at` is RFC3339 here (see {@link TrustRowWire} drift caveat).
 */
export interface TrustListWire {
  items: TrustEntryWire[];
  truncated: boolean;
}

/** One Tauri `TrustListWire` row — `TrustEntryWire`; `decided_at` RFC3339 UTC. */
export interface TrustEntryWire {
  path: string;
  kind: string;
  decision: string;
  decided_at: string;
}

/**
 * One `trusted_paths` row — `hylla_settings::TrustedPath`. `path` is canonical-
 * absolute; `decision` is only ever `"trusted"`/`"denied"` (never `"unknown"`).
 * `kind`/`decision` are the NARROWED unions (validated fail-loud at the client
 * seam, never `as`-cast off a raw wire string). See {@link TrustKind} for the
 * D2/T4a wire-shape caveat.
 */
export interface TrustedPath {
  path: string;
  kind: TrustKind;
  decision: StorableTrustDecision;
  /**
   * Recording time as Unix epoch SECONDS — the devserver leg's native form
   * (pass-through on the live-tested path); the Tauri leg's RFC3339 string is
   * converted to this at the client seam so ONE canonical type crosses the
   * FE surface. `new Date(decided_at * 1000)` to render.
   */
  decided_at: number;
}

/**
 * Normalized client-side trust listing — the ONE shape `HyllaClient.trustList`
 * resolves to on BOTH legs. `truncated` is the explicit non-silent cut signal:
 * the Tauri leg passes the crate's flag through; the devserver
 * leg fully drains, so `truncated` is set only when a caller-supplied `limit`
 * client-side-slices rows that DID come back (never a silently swallowed cap).
 */
export interface TrustListing {
  items: TrustedPath[];
  truncated: boolean;
}

/**
 * A path a GDD leg refused that no decision covers yet — the app asks the owner
 * about it. Same shape on both legs (`TrustRequestWire` / `GET /trust_requests`).
 */
export interface TrustRequest {
  path: string;
  kind: TrustKind;
}

/**
 * The names Hylla SEEDS — a byte-exact mirror of the Rust golden snapshot
 * (`golden_event_name_snapshot` in `crates/hylla-workflow/src/event.rs`), in
 * seed order. A test reads that golden and fails on any drift, so this list is
 * never restated from memory.
 *
 * WHY "seeded" and not "all": event names are an OPEN registry. A user
 * declares their own, and the engine refuses an UNDECLARED one loudly at emit.
 * So this is the floor of the vocabulary, never its ceiling.
 */
export const SEEDED_WORKFLOW_EVENT_NAMES = [
  "run_started",
  "run_failed",
  "run_cancelled",
  "workflow_completed",
  "step_scheduled",
  "step_started",
  "step_completed",
  "step_failed",
  "step_retrying",
  "step_skipped",
  "gate_passed",
  "gate_blocked",
  "human_gate_waiting",
  "human_gate_resumed",
  "qa_failed_repeated",
  "audit_discrepancy",
  "fusion_panel_completed",
  "fusion_degraded",
  "agent_spawned",
  "agent_promoted_to_audit",
  "human_gate_expired",
  "conditional_evaluating",
] as const;

/** One name Hylla itself seeds — the subset a consumer may reason about. */
export type SeededWorkflowEventName =
  (typeof SEEDED_WORKFLOW_EVENT_NAMES)[number];

/**
 * A workflow-event name on the wire. OPEN by ruling: a user-declared
 * name is an ordinary member, so a CLOSED union is the wrong TYPE here — it
 * would make a valid declaration a compile error and would let a consumer
 * `switch` exhaustively over a vocabulary it cannot know. The seeded members
 * stay spelled out so they still narrow and still complete in an editor.
 */
export type WorkflowEventName =
  | SeededWorkflowEventName
  | (string & Record<never, never>);

/**
 * One durable workflow-event log row on the wire — byte-mirror of the serde-pure
 * `hylla_fe_api::WorkflowEvent` DTO (`crates/hylla-fe-api/src/dto.rs`), itself an
 * inline map of `hylla_settings::EventRow` (`event_log.rs:31-49`; that struct has
 * NO `Serialize` derive, so the wire DTO lives in fe-api). Nullable columns are
 * `None` → `null` for run-scoped events with no step instance.
 */
export interface WorkflowEvent {
  /** Monotonic UUIDv7 string — primary key AND the `after` replay cursor. */
  id: string;
  /** Emission wall-clock (Unix MILLISECONDS; denormalized from `id`'s prefix). */
  ts_ms: number;
  /** Coarse event scope (denormalized filter index; single source = `name`). */
  scope: string;
  /** Owning run id, or `null` for a non-run-scoped event. */
  run_id: string | null;
  /** Owning workflow id, or `null`. */
  workflow: string | null;
  /** `/`-joined step-instance path, or `null` when the event targets no step. */
  step_key: string | null;
  /** The event name — a DECLARED {@link WorkflowEventName}, seeded or user-minted. */
  name: WorkflowEventName;
  /**
   * Arbitrary per-event JSON payload (`serde_json::Value`; DB `CHECK(json_valid)`
   * guarded). `unknown`, never `any` — a consumer narrows before use.
   */
  payload: unknown;
  /** Id of the event that caused this one, or `null` when nothing caused it —
   * the durable join that answers "why did this run". */
  caused_by: string | null;
}

/** One declared board column — mirror of `hylla_fe_api::KanbanColumn`. */
export interface KanbanColumn {
  /** The id a card's `column` holds. */
  name: string;
  /** The declared words to show for it; absent or `null` when none are declared. */
  label?: string | null;
  position: number;
  /** The person hid it; Show brings it back. */
  hidden?: boolean;
  /** Its cards are the person's alone: no agent reads them. */
  private?: boolean;
  /** One of the board's colours; `null` for none. */
  colour?: string | null;
  /**
   * Its cards' ids in "Your order", top first: pinned cards, the latest
   * activity first; then every card with activity since the person last
   * ordered the column, the latest first; then the cards in the order the
   * person put them.
   */
  order?: string[];
}

/** One run node of the work graph — mirror of `hylla_fe_api::KanbanRun`. */
export interface KanbanRun {
  /** Work-graph node id. */
  id: string;
  /** The run id the event log carries. */
  run_id: string;
  /** Owning workflow id; empty when the run named none. */
  workflow: string;
}

/** One card at its current column — mirror of `hylla_fe_api::KanbanCard`. */
export interface KanbanCard {
  /** Work-graph node id. */
  id: string;
  run_id: string;
  step_key: string;
  /** The column the card's open window records; may be undeclared. */
  column: string;
  /** Files attached to the card itself, in the order they were added. */
  attachments?: KanbanAttachment[];
  /** Who created the card. */
  author: string;
  /** As {@link KanbanFreeCard.created_seq}. */
  created_seq: number;
  /** As {@link KanbanFreeCard.topped_seq}. */
  topped_seq: number;
  /** As {@link KanbanFreeCard.updated_seq}. */
  updated_seq: number;
  /**
   * Comments on the card, in the order they were added. A line the board
   * wrote to record a change to the card is in `history`, never here.
   */
  comments: KanbanEntry[];
  /**
   * The card's history: each line the board wrote for a move, pin, style,
   * archive, restore, edit, re-parent or recipients change, oldest first, of
   * kind `board_change`. Absent when empty or from a desktop that sends none.
   * On a card read without its thread it holds only each line that adds a
   * recipient (`change.action` `recipients`, `change.added` non-empty), its
   * `body` empty, so the board can show a card that now goes to someone as
   * new to them.
   */
  history?: KanbanEntry[];
  /** Every question on the card, answered or open, in the order they were added. */
  questions: KanbanQuestion[];
  /** Outcomes recorded on the card, in the order they were added. */
  outcomes: KanbanEntry[];
  /**
   * Everyone who has written on the card, its maker first, each once: who
   * "Respond all" addresses, and whom a write may name. Absent from a
   * desktop that sends none.
   */
  writers?: string[];
  /** As {@link KanbanFreeCard.position}. */
  position?: number | null;
  /** As {@link KanbanFreeCard.touched_seq}. */
  touched_seq?: number;
  /** As {@link KanbanFreeCard.thread_held}. */
  thread_held?: boolean;
  /** As {@link KanbanFreeCard.thread_stale}. */
  thread_stale?: boolean;
}

/** What a thread entry is — `hylla_fe_api::KanbanEntry::kind`. */
export type KanbanEntryKind =
  | "comment"
  | "escalation"
  | "board_change"
  | "outcome"
  | "answer"
  | "question";

/** One comment, outcome or answer — mirror of `hylla_fe_api::KanbanEntry`. */
export interface KanbanEntry {
  /** Work-graph node id. */
  id: string;
  /** What it is. Absent from a desktop that sends none. */
  kind?: KanbanEntryKind;
  /** Its declared label; `null` for none. */
  label?: string | null;
  /** Whether it notifies whoever `to` names; `null` when not recorded. */
  notify?: boolean | null;
  /**
   * The board change a `board_change` line records: `action` (moved,
   * reordered, pinned, unpinned, archived, restored, edited, styled,
   * reparented, recipients) and its details. A `reparented` line names the
   * card it left (`from`) and the one it went under (`to`), each absent for
   * none. A `recipients` line names who was `added` and `removed`.
   */
  change?: ({ action: string } & Record<string, unknown>) | null;
  author: string;
  body: string;
  /** Files attached to it, in the order they were added. */
  attachments?: KanbanAttachment[];
  /**
   * Who it was sent to; empty on an outcome and on anything that named no
   * one, which is never sent. Absent from a desktop that sends none.
   */
  to?: string[];
  /**
   * When it was written, RFC 3339 in UTC; `null` when the time was not
   * kept.
   */
  sent_at?: string | null;
  /** How far it has got with each recipient, in the order recorded. */
  receipts?: KanbanReceipt[];
  /** On the answer to a settings request, the person's decision. */
  settings_decision?: KanbanSettingsDecision;
  /** What its text links to, by key. The keys must match the references in the text. */
  links?: KanbanLink[];
}

/**
 * One link an item's text makes — mirror of `hylla_fe_api::KanbanLink`: the
 * text holds `[label](./ref/<key>)`, and this says what `key` points at.
 */
export interface KanbanLink {
  /** Unique within the item. */
  key: string;
  target: KanbanLinkTarget;
}

/** What a link points at — mirror of `hylla_fe_api::KanbanLinkTarget`. */
export type KanbanLinkTarget =
  /** A card; `title` is its title at this read, absent once it is deleted. */
  | { kind: "card"; id: string; title?: string }
  /**
   * A comment, question, answer or outcome; `entry` says which, so a link to
   * one the board does not show can still name it. Absent when its id does
   * not say. `card_id` is the card it is on; absent on a link stored before
   * links named it.
   */
  | {
      kind: "comment";
      id: string;
      entry?: KanbanLinkedEntry;
      card_id?: string;
    }
  /** A file in the card's files; `lines` absent for the whole file. */
  | {
      kind: "file";
      attachment_id: string;
      lines?: { start: number; end: number };
    }
  /**
   * A person or an agent, by board identity, with the name the board knew
   * them by at this read; no name when no identity holds the id.
   */
  | { kind: "person"; id: string; name?: string }
  /**
   * Something the reader may not see: the link is there, and
   * nothing of what it points at is said.
   */
  | { kind: "unseen" };

/** Which thread item a link names — mirror of `hylla_fe_api::KanbanLinkedEntry`. */
export type KanbanLinkedEntry = "comment" | "question" | "answer" | "outcome";

/**
 * Whether a linked file differs today from the bytes its link pinned —
 * mirror of `hylla_work::Changed`. Computed at each ask, never stored.
 */
export type KanbanLinkChanged =
  | { state: "unchanged" }
  | { state: "edited" }
  /** No file there in its branch's head; a rename reads so. */
  | { state: "gone" }
  | { state: "unknown"; reason: "branch_gone" | "repo_unreadable" }
  /** Pinned by its bytes, not a commit. */
  | { state: "not_tracked" };

/** One linked file on a card as it reads today — `hylla_fe_api::links::LinkFileStatus`. */
export interface KanbanLinkFileStatus {
  attachment_id: string;
  /** Absent when the file is not trusted yet: nothing was read for it. */
  changed?: KanbanLinkChanged;
  trust_required: boolean;
}

/** Why a pinned commit cannot be shown — mirror of `hylla_work::RevisionReason`. */
export type KanbanRevisionReason =
  | "not_in_repo"
  | "repo_missing"
  | "not_a_git_repo"
  | "shallow"
  | "lfs_pointer"
  | "unreadable";

/**
 * What a linked file reads as by its pin, without its bytes — mirror of
 * `hylla_fe_api::work_board::LinkRead`. The bytes of a `pinned` file come
 * through `attachmentRead`, which reads the same pin.
 */
export type KanbanLinkRead =
  | {
      outcome: "pinned";
      attachment: KanbanAttachment;
      changed: KanbanLinkChanged;
      /** How many lines the pinned bytes hold. */
      lines: number;
      /** Absent for a file pinned by its bytes. */
      commit?: string;
      /** The branch "changed since" compares with; absent with `commit`. */
      branch?: string;
    }
  | {
      outcome: "revision_unavailable";
      attachment: KanbanAttachment;
      commit: string;
      reason: KanbanRevisionReason;
      detail: string;
    }
  | { outcome: "content_changed"; attachment: KanbanAttachment }
  | { outcome: "content_gone"; attachment: KanbanAttachment; reason: string }
  /** Nothing was read, not the repository and not the file. */
  | { outcome: "trust_required"; trust: AttachmentTrust };

/** Every linked file on a card — `hylla_fe_api::links::LinkStatus`. */
export interface KanbanLinkStatus {
  files: KanbanLinkFileStatus[];
}

/**
 * One link the person's text makes, as the composer sends it — mirror of
 * `hylla_fe_api::LinkRequest`: the text holds `[label](./ref/<key>)`.
 */
export interface LinkRequest {
  /** Unique within the item: ASCII letters, digits, `-` and `_`. */
  key: string;
  target: LinkRequestTarget;
}

/** What a sent link points at — mirror of `hylla_fe_api::LinkRequestTarget`. */
export type LinkRequestTarget =
  | { kind: "card"; id: string }
  | { kind: "comment"; id: string }
  /**
   * A file on the desktop, attached with the item and pinned there; `lines`
   * absent for the whole file.
   */
  | {
      kind: "file";
      path: string;
      lines?: { start: number; end: number };
      branch?: string;
    }
  /**
   * A person or an agent picked with "@", by the name they were
   * picked under; the write finds their id. Only `to` sends.
   */
  | { kind: "person"; name: string; id?: string };

export type {
  LinkCandidate,
  LinkCandidates,
  LinkCandidatesRequest,
  LinkMode,
} from "./linkTypes";

/** What linking a file would pin — `hylla_fe_api::card_write::LinkProbe`. */
export interface LinkProbe {
  file_name: string;
  place: "committed" | "untracked" | "copied_in";
  lines: number;
  /** Absent for a file pinned by its bytes. */
  commit?: string;
  branch?: string;
  branch_is_fallback: boolean;
  uncommitted_edits: boolean;
}

/**
 * A file on the desktop that a card or its thread points at — mirror of
 * `hylla_fe_api::KanbanAttachment`. A reference, never a copy: its bytes are
 * read by `attachment_id` alone, and only while they still hash to `sha256`.
 * Optional on every holder because a desktop that serves no attachments sends
 * no field. The file itself is read by id alone, on the desktop and the phone.
 */
export interface KanbanAttachment {
  attachment_id: string;
  /** The file's name, its last path segment, for a label. */
  file_name: string;
  /** Size in bytes when attached. */
  size: number;
  sha256: string;
  /** e.g. `image/png`. */
  media_type: string;
  /** Who attached it. */
  author: string;
  /**
   * When it was attached, RFC 3339 in UTC; `null` for a file attached before
   * the time was kept, absent from a desktop that sends none.
   */
  added_at?: string | null;
  /** The folder on the desktop the file is in: where it was saved. */
  folder?: string;
  /**
   * The file this one is a marked copy of, always on the same card; absent
   * for a file that is not a copy.
   */
  copy_of?: KanbanCopyOf | null;
  /**
   * What a link pinned the file to: the commit it is read from, or its bytes
   * when no commit held it; absent for a file attached without a link.
   */
  pin?: KanbanAttachmentPin | null;
}

/** What a linked file is pinned to — mirror of `hylla_fe_api::KanbanAttachmentPin`. */
export type KanbanAttachmentPin =
  | { kind: "commit"; commit: string; branch: string }
  | { kind: "content" };

/** The file a marked copy was made from — mirror of `hylla_fe_api::KanbanCopyOf`. */
export interface KanbanCopyOf {
  attachment_id: string;
  /** The original's name, for "marked copy of …". */
  file_name: string;
}

/**
 * One marked copy sent with a comment — mirror of `hylla_fe_api::MarkupCopy`:
 * the copy's path on the desktop and the file it was made from.
 */
export interface MarkupCopySend {
  path: string;
  original:
    | { kind: "attachment"; attachment_id: string }
    | { kind: "file"; path: string };
}

/**
 * Where a new attachment made while working in one folder is saved — mirror
 * of `hylla_fe_api::attachment_save::AttachmentPlace`.
 */
export interface AttachmentPlace {
  /** The project's root: its git repository's, or the folder itself. */
  project: string;
  /** Whether the project is a git repository. */
  in_repo: boolean;
  /**
   * Where a new file goes; `null` until one is chosen outside a repository,
   * or while the folder set is not inside the project's `.hylla` folder.
   */
  folder: string | null;
  /** Whether the project has a choice of its own, usable or not. */
  chosen: boolean;
  /**
   * Where Hylla's file browser opens to choose a folder: the attachments
   * folder inside the project's `.hylla` folder. It may not exist yet.
   */
  choose_in: string;
}

/**
 * The project the desktop has open — mirror of the desktop's `OpenProject`.
 */
export interface OpenProject {
  /** The project's root; absent or `null` when none is open. */
  project?: string | null;
}

/**
 * One new file saved on the desktop for attaching — mirror of
 * `hylla_fe_api::attachment_save::SavedAttachment`.
 */
export interface SavedAttachment {
  /** Absolute path on the desktop. */
  path: string;
  /** Its name, which can differ from the one sent when that was taken. */
  file_name: string;
  size: number;
  sha256: string;
  /** Read off the bytes, e.g. `image/png`. */
  media_type: string;
}

/**
 * Whether the owner trusts a linked file to be opened: trusted inside a
 * trusted folder (the VS Code model). `changed` means they
 * said "Don't open" when the file's content was different, so Hylla asks
 * again; `unknown` means the file is outside every trusted folder.
 */
export type FileTrustState = "trusted" | "denied" | "changed" | "unknown";

/**
 * What Hylla knows about a linked file it is asked to open — mirror of
 * `hylla_fe_api::work_board::AttachmentTrust`. It rides the refusal of a read
 * and is what the "trust this file?" prompt shows.
 */
export interface AttachmentTrust {
  attachment_id: string;
  state: FileTrustState;
  file_name: string;
  /** The file's full path on the desktop. */
  path: string;
  size: number;
  media_type: string;
  sha256: string;
  /** The name whoever attached it gave. Hylla cannot check it. */
  attached_by: string;
  /** What it hangs on: `card`, `comment`, `question`, `answer`, `outcome`. */
  attached_to: string;
  /** The card that belongs to; absent when it has no title. */
  card_title?: string;
  /**
   * The commit a linked file is pinned to: its bytes, path and size are that
   * commit's, not today's file. Absent for a file not pinned to a commit.
   */
  commit?: string;
  /**
   * The folder a "trust" answer covers: the one the file lives in, so every
   * file in it opens after one answer. Absent only for a
   * file at the filesystem root, which no answer may trust whole.
   */
  folder?: string;
  /** The trusted folder the file sits inside, when it is in one. */
  trusted_folder?: string;
}

/** One stored file decision — mirror of `hylla_fe_api::work_board::FileTrustRow`. */
export interface FileTrustRow {
  path: string;
  decision: "trusted" | "denied";
  /** Unix seconds. */
  decided_at: number;
}

/** One question with the answers that settle it — mirror of
 * `hylla_fe_api::KanbanQuestion`. Open while `answers` is empty. */
export interface KanbanQuestion {
  /** A scoped read failure; no question words may stand in for it. */
  error?: string;
  /** Work-graph node id, the `question_id` an answer names. */
  id: string;
  author: string;
  /** One-line title; `null` for a question written without one. */
  title: string | null;
  body: string;
  /** As {@link KanbanEntry.label}. */
  label?: string | null;
  /** As {@link KanbanEntry.notify}. */
  notify?: boolean | null;
  /** Id of the question this one follows up, when it is a follow-up. */
  caused_by: string | null;
  /**
   * Whether the card raised this question about itself, from its own words.
   * Absent from a backend that does not send it.
   */
  raised_by_card?: boolean;
  answers: KanbanEntry[];
  /** Files attached to the question, in the order they were added. */
  attachments?: KanbanAttachment[];
  /** As {@link KanbanEntry.to}. */
  to?: string[];
  /** As {@link KanbanEntry.sent_at}. */
  sent_at?: string | null;
  /** As {@link KanbanEntry.receipts}. */
  receipts?: KanbanReceipt[];
  /**
   * The settings change this question asks the person to approve; absent on
   * every other question. Only Approve or Deny answers it.
   */
  settings_request?: KanbanSettingsRequest;
  /** As {@link KanbanEntry.links}. */
  links?: KanbanLink[];
}

/** A settings change an agent asks the person to approve — mirror of
 * `hylla_fe_api::KanbanSettingsRequest`. */
export interface KanbanSettingsRequest {
  /** Why, in the agent's words; `null` when it gave none. */
  reason?: string | null;
  /** The settings tools the agent called, in order. */
  tools: string[];
  /** Every setting the request changes. */
  changes: KanbanSettingChange[];
}

/** One setting a request changes — mirror of
 * `hylla_fe_api::KanbanSettingChange`. */
export interface KanbanSettingChange {
  setting: string;
  /** Which part of the setting. */
  field: string;
  /** What it is now; `null` where it is not set yet. */
  from: string | null;
  /** What it becomes; `null` where it is removed. */
  to: string | null;
  /** The same change in the Settings window's own words. */
  words: KanbanSettingWords;
  /** Only on an open request whose setting changed after it was asked: what
   * it held then. `from` and `words.from` say what it holds now. */
  asked_from?: KanbanAskedFrom | null;
}

/** What a setting held when a request was made, once it changed since —
 * mirror of `hylla_fe_api::KanbanAskedFrom`. */
export interface KanbanAskedFrom {
  from?: string | null;
  words?: string | null;
}

/** One change as the person reads it, named by the desktop's one table of
 * setting names — mirror of `hylla_fe_api::KanbanSettingWords`. */
export interface KanbanSettingWords {
  name: string;
  /** Where it is in Settings, e.g. "Settings › Board"; `null` if nowhere. */
  place?: string | null;
  /** What it reads now; `null` where it is not set. */
  from?: string | null;
  /** What it will read; `null` where it is removed. */
  to?: string | null;
}

/** The person's decision on a settings request — mirror of
 * `hylla_fe_api::KanbanSettingsDecision`. */
export interface KanbanSettingsDecision {
  approved: boolean;
  comment?: string | null;
  /** How many stored rows the approval wrote; 0 for a denial. */
  changed: number;
}

/** Approve or Deny on a settings request — mirror of
 * `hylla_fe_api::CardDecision`. */
export type CardDecision = "approve" | "deny";

/** What an accepted answer wrote and how the resumed run ended — mirror of
 * `hylla_fe_api::CardAnswerOutcome`. The run fields are all `null` for a
 * board card, which resumes no run. */
export interface CardAnswerOutcome {
  answer_id: string;
  run_id: string | null;
  step_key: string | null;
  /** `completed`, `failed`, `cancelled` or `suspended`. */
  run_status: string | null;
  /** Why what the answer released was not pushed to the agents it held. */
  queue_push_failed?: string;
  /**
   * Present when the asker is not running now and gets the answer when a
   * session takes the name, when a default recipient was left out because it
   * is not running now, or when who runs under its names could not be
   * checked. The answer is stored either way.
   */
  not_held?: NotHeld;
}

/**
 * What the core told the sender of a stored write about its names: a reply's
 * asker not running now, defaults left out because they are not running, or
 * that who runs could not be checked — mirror of `hylla_fe_api::NotHeld`.
 */
export interface NotHeld {
  /**
   * Each such name. Empty when who runs could not be checked, or when the
   * note names each name itself.
   */
  names: string[];
  /** What that means for the write, in the core's own words. */
  note: string;
}

/**
 * Which draft — mirror of `hylla_fe_api::drafts::DraftTargetRequest`: the
 * comment on a card, or the answer to one of its questions.
 */
export interface DraftTarget {
  card_id: string;
  question_id?: string;
}

/**
 * The person's unsent comment or answer as every device reads it — mirror of
 * `hylla_fe_api::drafts::KanbanDraft`.
 */
export interface KanbanDraft extends DraftTarget {
  text: string;
  /** Whom they picked; may be no one. */
  to: string[];
  links?: LinkRequest[];
  /** This version: the next save names it. */
  version: string;
  /** When it was saved, RFC 3339 in UTC. */
  at: string;
}

/**
 * What a draft save did — mirror of `hylla_fe_api::drafts::DraftSaveOutcome`.
 * Only `saved` writes. `stale`: `current` is what another device left there;
 * `gone`: the card was deleted. `message` is said to the person as it is. A
 * refusal's `kind` is `run_card`, `not_on_board`, `not_a_card`, `bad_version`,
 * `bad_draft`, `bad_recipient`, `bad_link`, `archived`, or a newer one.
 */
export type DraftSaveOutcome =
  | { outcome: "saved"; draft: KanbanDraft }
  | { outcome: "stale"; current?: KanbanDraft }
  | { outcome: "gone" }
  | { outcome: "archived"; message: string }
  | { outcome: "refused"; kind: string; message: string };

/** What a draft removal did — mirror of `hylla_fe_api::drafts::DraftClearOutcome`. */
export type DraftClearOutcome =
  | { outcome: "cleared" }
  | { outcome: "stale"; current?: KanbanDraft };

/**
 * A board card as a move or an archive left it — mirror of
 * `hylla_fe_api::CardChangeOutcome`.
 */
export interface CardChangeOutcome {
  /** Keys removed when the person deleted their last references. */
  dropped_links?: string[];
  card_id: string;
  /** The card's version now. */
  version: string;
  /** The column it is in now. */
  column: string;
  /** Whether it is off the board. */
  archived: boolean;
  /** Whether it is pinned. Absent from a desktop that sends none. */
  pinned?: boolean;
  /** Its title now. */
  title?: string | null;
  /** Its kind now. */
  kind?: string | null;
  /** Its colour now. */
  colour?: string | null;
  /** Why what a move, an archive or a restore released was not pushed to the agents it held. */
  queue_push_failed?: string;
  /**
   * Present when who runs under a name an edit of who the card goes to added
   * could not be checked. The write is stored then; an added name not running
   * refuses the edit.
   */
  not_held?: NotHeld;
}

/** A move preserves the card fields even when no new version is written. */
export interface CardMoveOutcome extends CardChangeOutcome {
  /** Who requested the move, not necessarily the card version's author. */
  actor: string;
  /** Whether the move wrote a column change or an order. */
  changed: boolean;
  /** What the queue left undone beside the move, which stands, and why. */
  queue_warning?: string;
}

/** What a card or comment the person wrote became — mirror of `hylla_fe_api::CardWriteOutcome`. */
export interface CardWriteOutcome {
  /** The card or comment written. */
  node_id: string;
  /** The card it is, or is on. */
  card_id: string;
  /** How many files were attached with it. */
  attached: number;
  /**
   * Present when a default recipient was left out because it is not running
   * now, or when who runs under its names could not be checked. The write is
   * stored either way.
   */
  not_held?: NotHeld;
}

/** What a card delete closed — mirror of `hylla_fe_api::CardDeleteOutcome`. */
export interface CardDeleteOutcome {
  card_id: string;
  /** The card and every node of its thread. */
  nodes_closed: number;
  /** Each duty of the card still open: unreadable rows, or all when the queue's step did not run. */
  assignments_left?: string[];
  /** Each duty of the card the delete ended: kept, in the queue's finished state. */
  duties_ended?: string[];
  /** Why the queue's step after the delete failed, or a row it could not read; the delete stands. */
  queue_push_failed?: string;
}

/**
 * What the developer presents to start one declared workflow — mirror of
 * `hylla_fe_api::WorkflowStartRequest`.
 *
 * `capability` is a LIVE CREDENTIAL from `hylla capability mint`. It rides one request and is
 * never persisted, never logged and never put in a URL.
 */
export interface WorkflowStartRequest {
  workflow_id: string;
  artifact_id: string;
  branch: string;
  snapshot: number;
  capability: string;
  hook_seed: number;
}

/** Where a started run got to — mirror of `hylla_fe_api::WorkflowStartOutcome`. */
export interface WorkflowStartOutcome {
  /** The run the grant admitted — the join key into the event log and the board. */
  run_id: string;
  /** `completed`, `failed`, `cancelled` or `suspended`. */
  status: string;
  /** Failure detail when `failed`. */
  error: string | null;
  /** The declared gate's step key when `suspended`. */
  waiting_step: string | null;
}

/**
 * The kanban board read from the work graph — mirror of
 * `hylla_fe_api::KanbanBoard`. `columns` is the DECLARATION, in declared order;
 * a card naming a column outside it is still listed so the viewer can refuse it
 * loudly.
 */
export interface KanbanBoard {
  columns: KanbanColumn[];
  runs: KanbanRun[];
  /** Cards that are steps of a run. */
  cards: KanbanCard[];
  /** Cards tied to no run, in id order. */
  free_cards: KanbanFreeCard[];
  /**
   * Who this desktop writes the person's cards, comments and replies as;
   * `null` on a desktop that writes nothing as anyone. Absent from a desktop
   * that sends none.
   */
  person?: string | null;
  /**
   * Who a new card, comment or reply goes to unless the person picks
   * otherwise; empty when nothing is declared. Absent from a desktop that
   * sends none.
   */
  recipients_default?: string[];
  /**
   * Everyone the person may pick on any card, each by its current name:
   * each session an agent holds now or whose lock cannot be read, then the
   * person, then the declared defaults. The core decides who is on it; a
   * session whose agent has ended is left off until a new agent takes its
   * name. Absent from a desktop that sends none.
   */
  participants?: string[];
  /**
   * The sessions connected within the declared window, each of which the
   * person may take off the list. A session here is not always in
   * `participants`. Absent from a desktop that sends none.
   */
  sessions?: string[];
  /**
   * Older names, each mapped to the current name it means. Absent from a
   * desktop that sends none.
   */
  aliases?: Record<string, string>;
  /**
   * Cards off the board, the most recently archived first: the Archived lane.
   * Empty while the lane is hidden; `archived_count` says how many it holds.
   */
  archived_cards?: KanbanFreeCard[];
  /** How many cards the Archived lane holds, shown or hidden. */
  archived_count?: number;
  /** Whether the person shows the Archived lane; it ships hidden. */
  archived_lane_shown?: boolean;
  /**
   * Whether sub-cards show as their own cards, each with a chip naming its
   * parent, rather than inside their parent; it ships off.
   */
  sub_cards_separate?: boolean;
  /** The kinds a card may be, each with its colour. */
  card_kinds?: KanbanTag[];
  /** The labels a thread entry may carry, each with its colour. */
  entry_labels?: KanbanTag[];
  /** The colours the board offers, by the names the theme draws. */
  colours?: string[];
}

/**
 * What a board reader polls — mirror of `hylla_fe_api::KanbanBoardMark`. Two
 * marks that differ mean the board may read differently. Opaque: compared,
 * never taken apart.
 */
export interface KanbanBoardMark {
  mark: string;
}

/**
 * One card as the board shows it — mirror of `hylla_fe_api::KanbanCardRead`.
 * At most one half is set; both are null when the card is not on the board.
 */
export interface KanbanCardRead {
  card: KanbanCard | null;
  free_card: KanbanFreeCard | null;
  /**
   * The card's duties, as the person may see them; empty when it has none.
   * Absent when no duty was read: a card that is not there, or a read that
   * does not read them.
   */
  duties?: KanbanCardDuty[];
  /**
   * How many of the card's duty rows could not be read and are left out of
   * `duties`. Absent when every one was read.
   */
  duties_unreadable?: number;
}

/**
 * One duty on a card — mirror of `hylla_fe_api::KanbanCardDuty`. Its blockers
 * and their count are the ones the queue's row for the same duty shows.
 */
export interface KanbanCardDuty {
  /** Which duty, where one card holds several; absent for the card's one. */
  duty?: string;
  /** Who answers for it, by current name. */
  owner?: string;
  /** Who holds it and does the work, by current name. */
  assignee?: string;
  /** Its state, one the board's queue declares. */
  state: string;
  /** What it waits on, by node id, that the person may be told of. */
  blocked_by: string[];
  /** How many more it waits on that the person may not be told of. */
  blocked_out_of_sight: number;
  /** That an agent it named as owner or assignee has ended. */
  holder_ended?: KanbanHolderEnded;
}

/** That an agent a duty named has ended — mirror of `hylla_fe_api::KanbanHolderEnded`. */
export interface KanbanHolderEnded {
  /** The ended agent's board name, as current when the duty was marked. */
  name: string;
  /** The token of that one ending, such as the agent's short id. */
  ending: string;
  /** Who was told; empty when no notice could be written. */
  told: string[];
  /** Whether nobody held the queue, so the work has no one to answer for it. */
  orphaned: boolean;
  /** When it was marked, RFC 3339. */
  at: string;
}

/**
 * One card and the cards around it, as the person sees them now — mirror of
 * `hylla_fe_api::KanbanCardGraph`. The core read decides what is in it and
 * what is left out.
 */
export interface KanbanCardGraph {
  /**
   * The focus first, then the cards around it: its parent, its sub-cards,
   * the cards it links, the cards that link it and the cards it waits on.
   */
  cards: KanbanGraphCard[];
  /** The edges between those cards, by kind, then `from`, then `to`. */
  edges: KanbanCardEdge[];
  /** Whether the cards that wait on the focus were read. */
  waits_on_focus: KanbanWaitsOnFocus;
  /** What the read left out. */
  left_out: KanbanCardGraphLeftOut;
}

/**
 * Every card of the board the person sees now, and the edges between them —
 * mirror of `hylla_fe_api::KanbanBoardGraph`. The core read decides what is
 * in it and what is left out.
 */
export interface KanbanBoardGraph {
  /** The cards shown, in id order. */
  cards: KanbanGraphCard[];
  /** The edges between those cards, by kind, then `from`, then `to`; no edge names an entry. */
  edges: KanbanCardEdge[];
  /** What the read left out; `not_shown` is always zero. */
  left_out: KanbanCardGraphLeftOut;
}

/** One card of a {@link KanbanCardGraph} or a {@link KanbanBoardGraph}. */
export interface KanbanGraphCard {
  /** Work-graph node id of the card. */
  id: string;
  key: string;
  title: string | null;
  column: string | null;
  archived: boolean;
}

/**
 * What an edge between two cards means: `parent` (`from` is a sub-card of
 * `to`), `link` (`from` or an entry on it links `to`), or `wait` (a duty
 * on `from` waits on `to`; a wait never decides a level or a column).
 */
export type KanbanCardEdgeKind = "parent" | "link" | "wait";

/** One edge of a {@link KanbanCardGraph} or a {@link KanbanBoardGraph}, its ends by node id. */
export interface KanbanCardEdge {
  from: string;
  to: string;
  kind: KanbanCardEdgeKind;
  /**
   * The thread entry on the focus that a link from another card names.
   * Absent for every other edge.
   */
  entry?: string;
  /**
   * How many stored links the edge stands for. Absent when one, and for a
   * parent or a wait edge.
   */
  count?: number;
}

/**
 * Whether the cards that wait on the focus were read. `not_read`: a card
 * that waits on the focus shows only when it is in the graph for another
 * reason, so no such card is no proof that none waits.
 */
export type KanbanWaitsOnFocus = "not_read";

/**
 * What a {@link KanbanCardGraph} or a {@link KanbanBoardGraph} left out. All
 * zero and false means complete.
 */
export interface KanbanCardGraphLeftOut {
  /** Cards the reader may see past the read's bound. */
  cards: number;
  /** Ids around the focus the reader is not shown, as one count. */
  not_shown: number;
  /** A tie read stopped at its bound, so more ties exist. */
  ties_unread: boolean;
  /** Links to or from something that is neither a card nor an entry on one. */
  links_elsewhere: number;
  /** Waits on a card outside the graph, or on something that is no card. */
  waits_elsewhere: number;
  /** Waits the reader may not be told of. */
  waits_out_of_sight: number;
  /** Duty rows that could not be read. */
  duties_unreadable: number;
  /**
   * Archived cards the reader may see, left out of a board graph that does
   * not take them in. Always zero in a card graph.
   */
  archived: number;
  /**
   * Parent and link edges, in a board graph, from a shown card into a card
   * the graph left out. Always zero in a card graph.
   */
  ties: number;
}

/** How a board search matches its words — mirror of `hylla_work::SearchMode`. */
export type BoardSearchMode = "keyword" | "vector" | "mixed";

/** A state a card is in — mirror of `hylla_work::CardState`. */
export type BoardCardState = "active" | "archived" | "waiting";

/**
 * One board search — mirror of `hylla_work::BoardSearchRequest`. Every part
 * is optional; together they keep only cards that pass all of them.
 */
export interface BoardSearchRequest {
  query?: string;
  /** `keyword` when absent. Vector and mixed need board embeddings on. */
  mode?: BoardSearchMode;
  /** A keyword match needs every word somewhere on the card or its thread. */
  every_word?: boolean;
  columns?: string[];
  states?: BoardCardState[];
  /** The most cards one page returns; absent returns every match. */
  limit?: number;
  /** The `next_cursor` of the page before. */
  cursor?: string;
}

/** Why one card matched — mirror of `hylla_work::MatchReason`. */
export interface BoardMatchReason {
  via: "keyword" | "vector";
  field:
    | "title"
    | "body"
    | "step_key"
    | "comment"
    | "question"
    | "answer"
    | "outcome"
    | "attachment";
  /** The node holding the text: the card, or a node of its thread. */
  node: string;
  score: number;
  terms: string[];
}

/** One card a board search returned — mirror of `hylla_work::CardHit`. */
export interface BoardSearchHit {
  /** Work-graph node id, as `KanbanFreeCard.id` and `KanbanCard.id`. */
  id: string;
  key: string;
  score: number | null;
  reasons: BoardMatchReason[];
}

/** How many cards a board search matched — mirror of `hylla_work::MatchCount`. */
export type BoardSearchMatched = { exactly: number } | { at_least: number };

/** One page of a board search — mirror of `hylla_work::BoardSearchAnswer`. */
export interface BoardSearchAnswer {
  at_seq: number;
  cards: BoardSearchHit[];
  /**
   * How many cards matched, across all pages: every one, or at least so many
   * when a paged keyword search stopped reading once its page was sure.
   */
  matched: BoardSearchMatched;
  /** True when more matches follow this page. */
  truncated: boolean;
  next_cursor: string | null;
  /** The modes this host offers now; `keyword` alone while board embeddings are off. */
  modes: BoardSearchMode[];
}

/**
 * How the board is searched — mirror of `hylla_settings::BoardSearchSettings`,
 * the `board.search` settings row. The desktop holds the one validation
 * domain; a field it refuses is named in its message, with nothing written.
 */
export interface BoardSearchSettings {
  /** Whether card text is embedded, so search by meaning is offered. */
  embeddings: boolean;
  /** The `models.<id>` row that embeds the board; needed while on. */
  embedding_model?: string;
  /** The least cosine similarity, -1 to 1, a card needs; needed while on. */
  similarity_threshold?: number;
  /** How much the word ranking counts in a mixed search, 0 to 1. */
  keyword_weight: number;
  /** How much the meaning ranking counts in a mixed search, 0 to 1. */
  vector_weight: number;
  /** How long one board search may run, in milliseconds, before it is cut off. */
  search_deadline_ms: number;
}

/** Card eligibility controls delivery, not durable acknowledgement receipts. */
export interface BoardDeliverySettings {
  skip_states: ("active" | "archived" | "waiting")[];
  skip_columns: string[];
}

/** One card tied to no run — mirror of `hylla_fe_api::KanbanFreeCard`. */
export interface KanbanFreeCard {
  /** Work-graph node id. */
  id: string;
  title: string;
  /** The column the card's open window records; may be undeclared. */
  column: string;
  /** The branch its work happens on, once linked. */
  branch: string | null;
  body: string;
  /** Files attached to the card itself, in the order they were added. */
  attachments?: KanbanAttachment[];
  /** The card version this read saw; a new one on every change to the card. */
  version: string;
  /** Who created the card. */
  author: string;
  /**
   * The `work.db` write that created the card, counted from the first. It
   * orders cards by age and is not a clock time: `work.db` records none.
   */
  created_seq: number;
  /**
   * The `work.db` write that put the card on top: its creation, or the latest
   * escalation on it. "Newest first" orders by it.
   */
  topped_seq: number;
  /**
   * The latest `work.db` write to the card or its thread: an edit, a move, a
   * comment, a question, an answer or an outcome. Files attached later do not
   * count.
   */
  updated_seq: number;
  comments: KanbanEntry[];
  /** As {@link KanbanCard.history}. */
  history?: KanbanEntry[];
  questions: KanbanQuestion[];
  outcomes: KanbanEntry[];
  /** As {@link KanbanCard.writers}. */
  writers?: string[];
  /** As {@link KanbanEntry.to}: who the card was sent to when it was made. */
  to?: string[];
  /** As {@link KanbanEntry.sent_at}. */
  sent_at?: string | null;
  /** As {@link KanbanEntry.receipts}. */
  receipts?: KanbanReceipt[];
  /** Pinned to the top of its column in every sort. */
  pinned?: boolean;
  /** Its declared kind; `null` for none. */
  kind?: string | null;
  /** One of the board's colours; `null` for none. */
  colour?: string | null;
  /** Its place in its column's "Your order", from 0; `null` when archived. */
  position?: number | null;
  /** Off the board, in the Archived lane. */
  archived?: boolean;
  /**
   * The latest `work.db` write to anything the card shows, files and receipts
   * included. A reader holding the card as of a write has missed a change to
   * it exactly when this is later.
   */
  touched_seq?: number;
  /**
   * `false` when the read left the thread's texts out (the board list): every
   * entry keeps its id, kind, author, files and receipts, and its body is
   * empty until the card is read whole with `kanbanCard`. Absent means held.
   */
  thread_held?: boolean;
  /** The reader retained an earlier thread until a compatible whole read lands. */
  thread_stale?: boolean;
  /** What the card's own text links to, as {@link KanbanEntry.links}. */
  links?: KanbanLink[];
  /**
   * The node id of the card this one is under. Absent for a
   * card under no other.
   */
  parent?: string;
}

/** The fingerprints of the board's declarations a reader holds. */
export interface KanbanBoardHeld {
  columns?: string | null;
  /** Each column's "Your order", by column name. */
  orders?: Record<string, string>;
  runs?: string | null;
  recipients?: string | null;
  looks?: string | null;
  people?: string | null;
}

/**
 * What a reader holding the board as of one write asks for — mirror of
 * `hylla_fe_api::KanbanBoardSinceRequest`.
 */
export interface KanbanBoardSinceRequest {
  /** The `at` of the last answer held; 0 for the whole board. */
  since: number;
  /** The store the held copy came from; `null` when nothing is held. */
  store_id?: string | null;
  held?: KanbanBoardHeld;
}

/** The board's kinds, labels, colours and Archived lane switch. */
export interface KanbanBoardLooks {
  archived_lane_shown: boolean;
  /** As {@link KanbanBoard.sub_cards_separate}; absent from an older desktop. */
  sub_cards_separate?: boolean;
  card_kinds: KanbanTag[];
  entry_labels: KanbanTag[];
  colours: string[];
}

/** Who the board's pickers offer, as `KanbanBoard` carries it. */
export interface KanbanBoardPeople {
  participants: string[];
  sessions: string[];
  aliases: Record<string, string>;
}

/**
 * Everything on the board that changed after a reader's `since` — mirror of
 * `hylla_fe_api::KanbanBoardChanges`. Cards carry `thread_held: false`.
 */
export interface KanbanBoardChanges {
  /** The write this answer is pinned at: the reader's next `since`. */
  at: number;
  /** 0 when this is the whole board, and the reader drops what it held. */
  since: number;
  store_id: string;
  /** The desktop's fingerprint of the board; see `boardDigest`. */
  ids_digest: string;
  open_count: number;
  person: string | null;
  cards: KanbanCard[];
  free_cards: KanbanFreeCard[];
  /** Cards deleted since. */
  removed: string[];
  /** Cards that went to the Archived lane since. */
  archived: string[];
  archived_count: number;
  columns: KanbanColumn[] | null;
  orders: Record<string, string[]>;
  runs: KanbanRun[] | null;
  recipients_default: string[] | null;
  looks: KanbanBoardLooks | null;
  /** Absent from a desktop that sends none. */
  people?: KanbanBoardPeople | null;
  held: KanbanBoardHeld;
}

/** One page of the Archived lane — mirror of `hylla_fe_api::KanbanArchivedPage`. */
export interface KanbanArchivedPage {
  at: number;
  /** Most recently archived first, thread texts left out. */
  cards: KanbanFreeCard[];
  /** Where the next page starts; `null` when this page ends the lane. */
  next: string | null;
  /** How many cards the lane holds. */
  total: number;
}

/** How a board view keeps up — mirror of `hylla_fe_api::BoardSyncDecl`. */
export interface BoardSyncDecl {
  /** How often an open board asks whether anything moved, in ms. */
  mark_poll_ms: number;
  archived_page_bytes: number;
  /** Confirmation wait for a comment send, in milliseconds. */
  comment_timeout_ms: number;
}

/** One declared card kind or entry label — mirror of `hylla_fe_api::KanbanTag`. */
export interface KanbanTag {
  /** The id a card or an entry stores. */
  name: string;
  /** The words to show; `null` shows the name. */
  label: string | null;
  /** One of the board's colours; `null` for none. */
  colour: string | null;
}

/** One stored version of a card — mirror of `hylla_fe_api::KanbanCardVersion`. */
export interface KanbanCardVersion {
  version: string;
  author: string;
  title: string | null;
  body: string;
  column: string | null;
  archived: boolean;
  pinned: boolean;
  kind: string | null;
  colour: string | null;
  /** The `work.db` write it was made at. */
  written_seq: number;
  /** The write that replaced it; `null` for the version now. */
  replaced_seq: number | null;
}

/**
 * One change the person makes to the board's columns — mirror of
 * `hylla_fe_api::BoardColumnRequest`.
 */
export type BoardColumnRequest =
  | { op: "add"; name: string; label?: string | null }
  | { op: "rename"; name: string; label?: string | null }
  | { op: "reorder"; names: string[] }
  | { op: "hide"; name: string; hidden: boolean }
  | { op: "private"; name: string; private: boolean }
  | { op: "colour"; name: string; colour?: string | null }
  | { op: "remove"; name: string };

/**
 * One change the person makes to the board's colours, card kinds or entry
 * labels — mirror of `hylla_fe_api::BoardTagRequest`.
 */
export type BoardTagRequest =
  | { op: "add_colour"; name: string }
  | { op: "remove_colour"; name: string }
  | {
      op: "set_kind";
      name: string;
      label?: string | null;
      colour?: string | null;
    }
  | { op: "remove_kind"; name: string }
  | {
      op: "set_label";
      name: string;
      label?: string | null;
      colour?: string | null;
    }
  | { op: "remove_label"; name: string };

/**
 * How far one item has got with one of its recipients — mirror of
 * `hylla_fe_api::KanbanReceipt`. Written once per stage and never changed.
 */
export interface KanbanReceipt {
  /** The recipient. */
  to: string;
  /**
   * `delivered`: handed to the recipient's session. `received`: the
   * recipient said it read it. `pushed`: a push about it reached the
   * recipient's phone.
   */
  stage: "delivered" | "received" | "pushed";
  /** When, RFC 3339 in UTC. */
  at: string;
}

/**
 * One bounded page of {@link WorkflowEvent}s from `events_after` — byte-mirror of
 * `hylla_fe_api::WorkflowEventPage`. `truncated` is the explicit non-silent cut
 * signal: `true` iff an explicit `limit` cut off further rows, so
 * a caller resumes from the last item's `id` as the next `after` cursor.
 */
export interface WorkflowEventPage {
  items: WorkflowEvent[];
  truncated: boolean;
}

/**
 * Where the desktop app's views sit — mirror of
 * `hylla_settings::WorkbenchLayout`, the one `ui.workbench` row. View ids are
 * open strings; the app's registry decides what they mean.
 */
export interface WorkbenchLayout {
  version: 1;
  primarySide: "left" | "right";
  regions: {
    /** Rail order per sidebar. */
    primary: string[];
    secondary: string[];
    /** Views open in the main area, left to right. */
    main: string[];
  };
  /** Showing view per sidebar; null is folded. */
  active: { primary: string | null; secondary: string | null };
  /** The view last chosen per sidebar, kept while it is folded; null is none. */
  chosen: { primary: string | null; secondary: string | null };
  /** Main-area views folded to their edge; a subset of `regions.main`. */
  minimized: string[];
  /** Sizes the user chose, in px, by name: sidebar widths by sidebar id, and
   * panel and box sizes by a dotted key such as `kanban.card-sheet.width`. */
  sizes: Record<string, number>;
}
