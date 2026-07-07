import type {
  ArtifactRef,
  ArtifactSummary,
  EnrichmentCoverage,
  GraphView,
  GraphViewQuery,
  IngestRequest,
  IngestRunId,
  Page,
  SearchHit,
  SearchQuery,
} from "./types";

/**
 * Base URL for the `hylla-fe-api` axum devserver
 * (`crates/hylla-fe-api/src/bin/devserver.rs` binds `127.0.0.1:4952` by
 * default). Defaults to `""` (same-origin, relative paths) rather than the
 * devserver's own origin: the devserver has no `tower_http::cors::CorsLayer`
 * (fixing that is a `crates/hylla-fe-api` change, out of this FE lane's
 * authority), so a cross-origin `fetch`/`EventSource` from the Vite dev
 * origin would be CORS-blocked. `vite.config.ts`'s `server.proxy` forwards
 * every route this client/`src/lib/events.ts` calls to the devserver
 * same-process, so a relative path never leaves the page's origin.
 * Overridable via `VITE_HYLLA_API_BASE` for a differently-ported instance.
 *
 * Exported so `src/lib/events.ts` (the raw `EventSource` SSE seam, which
 * has no `Transport` to go through) can target the same devserver instance
 * without duplicating the env-var resolution.
 */
export const API_BASE: string =
  (import.meta.env.VITE_HYLLA_API_BASE as string | undefined) ?? "";

/** Thrown by every {@link ApiClient} method on a non-2xx response or a
 * network failure, so callers get one typed error shape regardless of
 * cause. */
export class ApiError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ApiError";
  }
}

/**
 * The transport seam: today `FetchTransport` talks to the axum devserver
 * over HTTP. A future Tauri build swaps in an adapter that instead calls
 * `@tauri-apps/api/core`'s `invoke(...)` per command, without any view
 * code (`ArtifactList`/`Search`/...) changing — every view depends only on
 * {@link ApiClient}, never on `fetch` directly.
 */
interface Transport {
  get<T>(path: string, params?: Record<string, string>): Promise<T>;
  post<T>(path: string, body: unknown): Promise<T>;
}

async function parseErrorBody(response: Response): Promise<string> {
  try {
    const body = (await response.json()) as { error?: string };
    return body.error ?? response.statusText;
  } catch {
    return response.statusText || `HTTP ${response.status}`;
  }
}

class FetchTransport implements Transport {
  async get<T>(path: string, params?: Record<string, string>): Promise<T> {
    // `new URL(relative, base)` requires `base` to be a valid absolute URL
    // — an empty-string `API_BASE` (the same-origin/proxy default) isn't
    // one, so fall back to the page's own origin, which resolves to the
    // exact same place a bare relative `fetch(path)` would hit anyway.
    const url = new URL(path, API_BASE || window.location.origin);
    for (const [key, value] of Object.entries(params ?? {})) {
      url.searchParams.set(key, value);
    }
    let response: Response;
    try {
      response = await fetch(url, { method: "GET" });
    } catch (cause) {
      const detail = cause instanceof Error ? cause.message : String(cause);
      throw new ApiError(
        `network error contacting ${url.toString()}: ${detail}`,
      );
    }
    if (!response.ok) {
      throw new ApiError(await parseErrorBody(response));
    }
    return (await response.json()) as T;
  }

  async post<T>(path: string, body: unknown): Promise<T> {
    // `new URL(relative, base)` requires `base` to be a valid absolute URL
    // — an empty-string `API_BASE` (the same-origin/proxy default) isn't
    // one, so fall back to the page's own origin, which resolves to the
    // exact same place a bare relative `fetch(path)` would hit anyway.
    const url = new URL(path, API_BASE || window.location.origin);
    let response: Response;
    try {
      response = await fetch(url, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
    } catch (cause) {
      const detail = cause instanceof Error ? cause.message : String(cause);
      throw new ApiError(
        `network error contacting ${url.toString()}: ${detail}`,
      );
    }
    if (!response.ok) {
      throw new ApiError(await parseErrorBody(response));
    }
    return (await response.json()) as T;
  }
}

/** The FE-facing client every view calls into — a thin typed wrapper over
 * {@link Transport} mirroring `hylla_fe_api::FeApi`'s method surface (the
 * subset this app's views use: `list_artifacts`/`search`). */
export class ApiClient {
  constructor(private readonly transport: Transport = new FetchTransport()) {}

  listArtifacts(): Promise<ArtifactSummary[]> {
    return this.transport.get<ArtifactSummary[]>("/artifacts");
  }

  search(query: SearchQuery): Promise<Page<SearchHit>> {
    return this.transport.post<Page<SearchHit>>("/search", query);
  }

  graphView(query: GraphViewQuery): Promise<GraphView> {
    return this.transport.post<GraphView>("/graph_view", query);
  }

  /** Starts a code-only ingest run; progress/terminal state streams over
   * SSE via `src/lib/events.ts#subscribeIngestEvents`, keyed by the
   * returned run id. */
  startIngest(request: IngestRequest): Promise<IngestRunId> {
    return this.transport.post<IngestRunId>("/ingest", request);
  }

  /** Bottom-up-summary coverage for one artifact's scope. */
  enrichmentCoverage(artifact: ArtifactRef): Promise<EnrichmentCoverage> {
    return this.transport.get<EnrichmentCoverage>("/enrichment_coverage", {
      artifact_id: artifact.artifact_id,
      branch: artifact.branch,
    });
  }
}

/** Shared singleton — every view imports this rather than constructing its
 * own client. */
export const api = new ApiClient();
