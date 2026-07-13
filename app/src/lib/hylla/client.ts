/**
 * The Hylla FE client: ONE typed surface over the {@link Transport} dual leg.
 * Every method presents the identical signature whether it lands on Tauri
 * `invoke` (desktop shell) or HTTP (devserver) — the ONLY per-method difference
 * is how the request is shaped for each wire (Tauri named-arg objects vs the
 * devserver's GET-query-flattened / POST-body routes), kept as a two-line
 * branch inside each method rather than a duplicated class (guarantees the two
 * legs can never drift in signature). Names/shapes mirror `hylla_fe_api::FeApi`
 * + the `hylla_*` Tauri commands in `app/src-tauri/src/hylla.rs`.
 */

import {
  DEFAULT_FE_API_URL,
  httpRequest,
  isTauriRuntime,
  resolveFeApiUrl,
  tauriInvoke,
  type Transport,
} from "./transport";
import type {
  ArtifactRef,
  ArtifactSummary,
  EnrichmentCoverage,
  GraphHead,
  GraphStats,
  GraphView,
  GraphViewQuery,
  IngestRequest,
  IngestSummary,
  NodeDetail,
  NodeId,
  Page,
  Scope,
  SearchHit,
  SearchQuery,
  StorableTrustDecision,
  TrustDecision,
  TrustedPath,
  TrustKind,
} from "./types";

/**
 * Flattens an `Option<Scope>` into the devserver's `{ artifact_id?, branch? }`
 * GET-query pair (`bin/devserver.rs` `ScopeParams`). Both `null` and `"Corpus"`
 * map to the empty pair — the HTTP GET contract cannot express `Corpus`
 * distinct from "no filter" (both-absent = whole-store/corpus there); the Tauri
 * leg keeps the real `Scope` instead, so no fidelity is lost on desktop.
 */
function scopeToQuery(scope: Scope | null): { artifact_id?: string; branch?: string } {
  if (scope === null || scope === "Corpus") return {};
  return { artifact_id: scope.Artifact.artifact_id, branch: scope.Artifact.branch };
}

/**
 * The FE-facing Hylla capability surface — the exact method set the graph UI,
 * search box, node inspector, ingest flow, and trust modal consume. Both
 * `createHyllaClient` implementations satisfy this identically.
 */
export interface HyllaClient {
  /** Every artifact storage tracks, for the artifact picker. */
  listArtifacts(): Promise<ArtifactSummary[]>;
  /** Filtered, decl-level-by-default view of one scope's graph (+ optional communities). */
  graphView(query: GraphViewQuery): Promise<GraphView>;
  /** Search-first query (imports facet + qualified-id ranking). */
  search(query: SearchQuery): Promise<Page<SearchHit>>;
  /** One node's full detail (itself + every incoming/outgoing edge). */
  nodeDetail(scope: Scope, id: NodeId): Promise<NodeDetail>;
  /** Whole-scope (or whole-store when `null`) aggregate counts. */
  graphStats(scope: Scope | null): Promise<GraphStats>;
  /** Cheap O(1) live-growth poll marker (F1) — poll this, refetch view when it moves. */
  graphHead(scope: Scope | null): Promise<GraphHead>;
  /** Runs a code-only ingest SYNCHRONOUSLY; resolves only once the batch has landed. */
  ingestStart(request: IngestRequest): Promise<IngestSummary>;
  /** Bottom-up summary coverage for one artifact's scope. */
  enrichmentCoverage(artifact: ArtifactRef): Promise<EnrichmentCoverage>;
  /**
   * Trust lookup for `path` (deepest-ancestor-wins) — `"unknown"` = no covering
   * row (refuse / ask). See {@link TrustKind} for the D2/T4a wire-shape caveat.
   */
  trustCheck(path: string): Promise<TrustDecision>;
  /**
   * Records a `"trusted"`/`"denied"` decision for `path` (upsert on canonical
   * path). `decision` is {@link StorableTrustDecision} — the `"unknown"` lookup
   * sentinel is rejected at COMPILE time, never sent to the write route.
   */
  trustSet(path: string, kind: TrustKind, decision: StorableTrustDecision): Promise<void>;
  /** Lists trusted/denied paths (bounded when `limit` given). */
  trustList(limit?: number): Promise<Page<TrustedPath>>;
}

/**
 * The single {@link HyllaClient} implementation, parameterized by {@link Transport}.
 * Each method dispatches on `transport.kind`; the HTTP arm targets the
 * `bin/devserver.rs` routes, the Tauri arm the `hylla_*` commands.
 */
class HyllaTransportClient implements HyllaClient {
  constructor(private readonly transport: Transport) {}

  async listArtifacts(): Promise<ArtifactSummary[]> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_list_artifacts")
      : httpRequest(t.baseUrl, "/artifacts");
  }

  async graphView(query: GraphViewQuery): Promise<GraphView> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_graph_view", { query })
      : httpRequest(t.baseUrl, "/graph_view", { body: query });
  }

  async search(query: SearchQuery): Promise<Page<SearchHit>> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_search", { query })
      : httpRequest(t.baseUrl, "/search", { body: query });
  }

  async nodeDetail(scope: Scope, id: NodeId): Promise<NodeDetail> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_node_detail", { scope, id })
      : httpRequest(t.baseUrl, "/node", { query: { ...scopeToQuery(scope), id } });
  }

  async graphStats(scope: Scope | null): Promise<GraphStats> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_graph_stats", { scope })
      : httpRequest(t.baseUrl, "/graph_stats", { query: scopeToQuery(scope) });
  }

  async graphHead(scope: Scope | null): Promise<GraphHead> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_graph_head", { scope })
      : httpRequest(t.baseUrl, "/graph_head", { query: scopeToQuery(scope) });
  }

  async ingestStart(request: IngestRequest): Promise<IngestSummary> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_ingest_start", { request })
      : httpRequest(t.baseUrl, "/ingest", { body: request });
  }

  async enrichmentCoverage(artifact: ArtifactRef): Promise<EnrichmentCoverage> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_enrichment_coverage", { artifact })
      : httpRequest(t.baseUrl, "/enrichment_coverage", {
          query: { artifact_id: artifact.artifact_id, branch: artifact.branch },
        });
  }

  async trustCheck(path: string): Promise<TrustDecision> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_trust_check", { path })
      : httpRequest(t.baseUrl, "/trust/check", { query: { path } });
  }

  async trustSet(path: string, kind: TrustKind, decision: StorableTrustDecision): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      await tauriInvoke("hylla_trust_set", { path, kind, decision });
      return;
    }
    await httpRequest(t.baseUrl, "/trust/set", { body: { path, kind, decision } });
  }

  async trustList(limit?: number): Promise<Page<TrustedPath>> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_trust_list", { limit: limit ?? null })
      : httpRequest(t.baseUrl, "/trust/list", {
          query: { limit: limit !== undefined ? String(limit) : undefined },
        });
  }
}

/**
 * Builds a {@link HyllaClient}. Transport auto-selects: Tauri `invoke` when
 * running in the desktop shell ({@link isTauriRuntime}), else HTTP to the
 * devserver at {@link resolveFeApiUrl} (`VITE_HYLLA_FE_API_URL` or the pinned
 * {@link DEFAULT_FE_API_URL}). Pass `opts` to force a leg — HTTP tests pin an
 * explicit `baseUrl`, bypassing runtime detection.
 *
 * @param opts optional forced transport (e.g. `{ transport: { kind: "http", baseUrl } }`)
 */
export function createHyllaClient(opts?: { transport?: Transport }): HyllaClient {
  const transport: Transport =
    opts?.transport ??
    (isTauriRuntime() ? { kind: "tauri" } : { kind: "http", baseUrl: resolveFeApiUrl() });
  return new HyllaTransportClient(transport);
}
