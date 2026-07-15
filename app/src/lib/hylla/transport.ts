/**
 * Dual-transport substrate for the Hylla FE client: a Tauri `invoke` leg (when
 * the app runs inside the desktop shell) and an HTTP-to-devserver leg (Vite
 * dev / Playwright / browser). WHY two legs behind one seam: the Playwright e2e
 * target is the axum devserver, never the Tauri IPC — but the shipped app talks
 * IPC. Keeping the transport choice HERE lets `client.ts` express one identical
 * typed surface regardless (HYLLA.md §9 FE seam).
 *
 * Errors are typed ({@link HyllaClientError}) and never swallowed — the React
 * layer surfaces `.message` via a `[role="alert"]`/`[data-tone="error"]` node.
 */

import { invoke } from "@tauri-apps/api/core";

/**
 * Failure category for a {@link HyllaClientError} — branch on this, never on
 * the message string (mirrors the Rust `thiserror` typed-variant policy):
 * - `network`: the HTTP request never got a response (fetch threw / offline).
 * - `http`: a response arrived with a non-2xx status (see `.status`).
 * - `tauri`: an `invoke` call rejected (backend command returned `Err`).
 * - `decode`: a 2xx/ok body failed to parse as the expected JSON shape.
 */
export type HyllaClientErrorKind = "network" | "http" | "tauri" | "decode";

/**
 * Every way a Hylla client call can fail, as ONE typed error. Carries the
 * originating `kind` (branchable), the HTTP `status` for `kind === "http"`, and
 * the underlying `cause` for chaining — so a caller never string-matches a
 * message to recover the failure mode.
 */
export class HyllaClientError extends Error {
  /** Branchable failure category. */
  readonly kind: HyllaClientErrorKind;
  /** HTTP status code, present only for `kind === "http"`. */
  readonly status?: number;
  /**
   * The underlying failure this wraps (fetch throw / invoke rejection / parse
   * error). Own field rather than the ES2022 `Error.cause` option — the lib
   * target is ES2020, whose `Error` ctor takes no options bag.
   */
  readonly cause?: unknown;

  /**
   * @param kind branchable {@link HyllaClientErrorKind}
   * @param message human-facing text (surfaced in `[role="alert"]`)
   * @param opts `status` for http failures, `cause` for chaining
   */
  constructor(
    kind: HyllaClientErrorKind,
    message: string,
    opts?: { status?: number; cause?: unknown },
  ) {
    super(message);
    this.name = "HyllaClientError";
    this.kind = kind;
    this.status = opts?.status;
    this.cause = opts?.cause;
  }
}

/**
 * The chosen wire path. `tauri` carries no config (the global `invoke` binds to
 * the host shell); `http` pins the devserver base URL. A discriminated union so
 * `client.ts` branches with an exhaustive `switch` (a future 3rd transport
 * fails to compile until every op handles it).
 */
export type Transport = { kind: "tauri" } | { kind: "http"; baseUrl: string };

/** Built-in devserver base URL — the pinned FE endpoint (docs/MVP_BUILD_PLAN.md). */
export const DEFAULT_FE_API_URL = "http://127.0.0.1:4952";

/**
 * Per-request HTTP deadline (ms). WHY a hard timeout (DL-27 F1): `fetch` has NO
 * default timeout — a stalled devserver route (backend wedged / TCP black hole)
 * would leave the promise pending FOREVER, latching the graph poller's
 * `inFlight` guard (`useGraphData.ts`) so no `[role="alert"]` ever fires and the
 * next poll tick can never re-arm. `AbortSignal.timeout` converts the hang into
 * a `kind: "network"` rejection, unlatching the poller and surfacing the error.
 * 10s > the slowest legit read (drained `graph_view` at corpus scale) yet short
 * enough that a wedged backend recovers within one poll cycle. Single named
 * const so the deadline is tuned in ONE place.
 */
export const HTTP_TIMEOUT_MS = 10_000;

/**
 * True when running inside the Tauri shell. Detection = presence of the
 * `__TAURI_INTERNALS__` global the runtime injects (v2's canonical probe) —
 * absent in Vite dev, the browser, and vitest's node env, all of which take the
 * HTTP leg. Guarded for a `globalThis` with no such key rather than assuming a
 * DOM `window`, so it is safe to call under node.
 */
export function isTauriRuntime(): boolean {
  return typeof globalThis !== "undefined" && "__TAURI_INTERNALS__" in globalThis;
}

/**
 * Resolves the devserver base URL: the `VITE_HYLLA_FE_API_URL` build/dev env
 * override, else {@link DEFAULT_FE_API_URL}. Read via `import.meta.env` (Vite's
 * sole env surface); a blank/undefined value falls through to the default
 * rather than binding an empty origin (fail-safe, not fail-silent — the default
 * is a real reachable endpoint).
 */
export function resolveFeApiUrl(): string {
  const fromEnv = import.meta.env?.VITE_HYLLA_FE_API_URL;
  return typeof fromEnv === "string" && fromEnv.length > 0 ? fromEnv : DEFAULT_FE_API_URL;
}

/** Query params for an HTTP GET — `undefined` values are dropped, never sent as "". */
export type HttpQuery = Record<string, string | undefined>;

/**
 * Low-level HTTP call against the devserver. Method inference: explicit
 * `method` wins; else `body` present ⇒ POST JSON, else GET with `query` (the
 * `DELETE /harness?prefix=` route needs the explicit override — it carries a
 * query but no body, which would otherwise infer GET). Every non-2xx becomes a
 * `kind: "http"` {@link HyllaClientError} (with the status + response text), a
 * fetch throw a `kind: "network"`, and a JSON parse failure a `kind: "decode"` —
 * so no failure ever returns a bogus value or is swallowed.
 *
 * A `204 No Content` body (the harness upsert/delete routes) parses to
 * `null as T` rather than a decode error — an empty body is the success signal,
 * not malformed JSON.
 *
 * @typeParam T the decoded response shape (caller-asserted against the Rust DTO)
 */
export async function httpRequest<T>(
  baseUrl: string,
  path: string,
  opts?: { query?: HttpQuery; body?: unknown; method?: "GET" | "POST" | "DELETE" },
): Promise<T> {
  const url = new URL(path, baseUrl);
  if (opts?.query) {
    for (const [k, v] of Object.entries(opts.query)) {
      if (v !== undefined) url.searchParams.set(k, v);
    }
  }
  const hasBody = opts?.body !== undefined;
  const method = opts?.method ?? (hasBody ? "POST" : "GET");
  let res: Response;
  try {
    res = await fetch(url, {
      method,
      headers: hasBody ? { "content-type": "application/json" } : undefined,
      body: hasBody ? JSON.stringify(opts?.body) : undefined,
      // Hard deadline: a hung route aborts as a `TimeoutError` DOMException,
      // caught below as `kind: "network"` — never a pending-forever promise.
      signal: AbortSignal.timeout(HTTP_TIMEOUT_MS),
    });
  } catch (cause) {
    // `AbortSignal.timeout` rejects with a `TimeoutError` DOMException; report it
    // distinctly (still `network` kind — no response arrived) so the surfaced
    // alert names the deadline rather than a generic connect failure.
    const timedOut = cause instanceof DOMException && cause.name === "TimeoutError";
    const reason = timedOut ? `timed out after ${HTTP_TIMEOUT_MS}ms` : "failed";
    throw new HyllaClientError("network", `request to ${url.pathname} ${reason}`, { cause });
  }
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new HyllaClientError("http", `${res.status} ${url.pathname}: ${detail}`, {
      status: res.status,
    });
  }
  // A 204 (or otherwise empty body) is a success signal, not JSON — return
  // `null as T` instead of tripping the decode path on `""` (harness routes).
  if (res.status === 204) return null as T;
  try {
    return (await res.json()) as T;
  } catch (cause) {
    throw new HyllaClientError("decode", `malformed JSON from ${url.pathname}`, { cause });
  }
}

/**
 * Low-level Tauri command call. Wraps an `invoke` rejection (the backend
 * `FeError` display string crosses the IPC boundary as a plain string) into a
 * `kind: "tauri"` {@link HyllaClientError}, so both legs raise the SAME typed
 * error type to `client.ts`.
 *
 * HARD DEADLINE (mirrors the HTTP leg, {@link HTTP_TIMEOUT_MS}; DL-27 F1): the
 * v2 `invoke` promise has NO timeout — a wedged Tauri command (hung backend
 * thread / dropped IPC reply) would pend FOREVER, latching a poller's `inFlight`
 * guard so no `[role="alert"]` ever fires and the next tick can never re-arm
 * (the exact stall the HTTP leg already defends). `Promise.race` against a timer
 * converts the hang into a `kind: "tauri"` rejection, unlatching the poller and
 * surfacing the banner. The timer is always cleared (win OR lose) so no stray
 * handle leaks past a fast resolve.
 *
 * @typeParam T the command's return shape (matches the Rust command signature)
 */
export async function tauriInvoke<T>(
  command: string,
  args?: Record<string, unknown>,
  timeoutMs: number = HTTP_TIMEOUT_MS,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(
      () =>
        reject(
          new HyllaClientError("tauri", `invoke ${command} timed out after ${timeoutMs}ms`),
        ),
      timeoutMs,
    );
  });
  try {
    return await Promise.race([invoke<T>(command, args), deadline]);
  } catch (cause) {
    // A timeout already IS the typed error — re-raise as-is, never re-wrap.
    if (cause instanceof HyllaClientError) throw cause;
    const message = typeof cause === "string" ? cause : `invoke ${command} failed`;
    throw new HyllaClientError("tauri", message, { cause });
  } finally {
    clearTimeout(timer);
  }
}
