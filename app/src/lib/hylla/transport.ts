/**
 * Dual-transport substrate for the Hylla FE client: a Tauri `invoke` leg (when
 * the app runs inside the desktop shell) and an HTTP-to-devserver leg (Vite
 * dev / Playwright / browser). WHY two legs behind one seam: the Playwright e2e
 * target is the axum devserver, never the Tauri IPC — but the shipped app talks
 * IPC. Keeping the transport choice HERE lets `client.ts` express one identical
 * typed surface regardless.
 *
 * Errors are typed ({@link HyllaClientError}) and never swallowed — the React
 * layer surfaces `.message` via a `[role="alert"]`/`[data-tone="error"]` node.
 */

import { BoardTransferError } from "@/lib/remote/boardTransfer";
import { boardUsesPhoneLink, isLinkFailure } from "@/mobile/ipc/routes";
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
   * The backend's error object, `{"error": "<message>", …}` plus any typed
   * refusal beside it, when the failure carried one. Branch on its fields,
   * never on the message.
   */
  readonly body?: WireErrorBody;
  /**
   * The text of a non-2xx answer as the backend sent it, without the status
   * and path `message` puts before it: its own words when it gave plain text.
   */
  readonly detail?: string;
  /**
   * The deadline (ms) the client gave up at, present only when it did. The
   * backend may still be working: giving up stops the wait, not the call.
   */
  readonly timeoutMs?: number;
  /**
   * True when the backend's answer had begun (its headers came) before the
   * call failed: the backend was reached, and a stalled or broken body is no
   * sign that it is away.
   */
  readonly responded?: boolean;
  /** Explicit evidence that a write was not attempted because its preflight failed. */
  readonly beforeSend?: boolean;

  /**
   * @param kind branchable {@link HyllaClientErrorKind}
   * @param message human-facing text (surfaced in `[role="alert"]`)
   * @param opts `status` for http failures, `cause` for chaining, `body` for
   *   the backend's error object, `detail` for its answer's text, `timeoutMs`
   *   for a deadline that fired, `responded` for an answer that had begun
   */
  constructor(
    kind: HyllaClientErrorKind,
    message: string,
    opts?: {
      status?: number;
      cause?: unknown;
      body?: WireErrorBody;
      detail?: string;
      timeoutMs?: number;
      responded?: boolean;
      beforeSend?: boolean;
    },
  ) {
    super(message);
    this.name = "HyllaClientError";
    this.kind = kind;
    this.status = opts?.status;
    this.cause = opts?.cause;
    this.body = opts?.body;
    this.detail = opts?.detail;
    this.timeoutMs = opts?.timeoutMs;
    this.responded = opts?.responded;
    this.beforeSend = opts?.beforeSend;
  }
}

/** The backend's error object: its message, and any typed data beside it. */
export type WireErrorBody = { error: string } & Record<string, unknown>;

/**
 * `value` as a {@link WireErrorBody}, reading a JSON string too: the phone's
 * relay carries a structured error as its JSON text.
 */
export function wireErrorBody(value: unknown): WireErrorBody | undefined {
  let parsed = value;
  if (typeof value === "string") {
    if (!value.startsWith("{")) return undefined;
    try {
      parsed = JSON.parse(value);
    } catch {
      return undefined;
    }
  }
  if (
    typeof parsed === "object" &&
    parsed !== null &&
    typeof (parsed as { error?: unknown }).error === "string"
  ) {
    return parsed as WireErrorBody;
  }
  return undefined;
}

/**
 * The chosen wire path. `tauri` carries no config (the global `invoke` binds to
 * the host shell); `http` pins the devserver base URL. A discriminated union so
 * `client.ts` branches with an exhaustive `switch` (a future 3rd transport
 * fails to compile until every op handles it).
 */
export type Transport = { kind: "tauri" } | { kind: "http"; baseUrl: string };

/**
 * Devserver base URL. Pinned twin of the Rust default bind:
 * two independently compiled constants, no shared source, no gate comparing
 * them — change one alone and the FE silently misses a live backend.
 */
export const DEFAULT_FE_API_URL = "http://127.0.0.1:4952";

/**
 * CONNECT deadline (ms): the response HEADERS must arrive within this. WHY:
 * `fetch` has NO default timeout — a stalled devserver route (backend wedged
 * / TCP black hole) would pend FOREVER, latching the graph poller's `inFlight`
 * guard (`useGraphData.ts`) so no `[role="alert"]` ever fires and the next tick
 * can never re-arm. An abort here converts the hang into a `kind: "network"`
 * rejection, unlatching the poller. 10s > any legit time-to-first-byte yet short
 * enough that a wedged backend recovers within one poll cycle. Also the default
 * deadline for {@link tauriInvoke} (single source of truth for both legs).
 */
export const HTTP_TIMEOUT_MS = 10_000;

/**
 * BODY-READ deadline (ms), armed ONLY after headers arrive — a SEPARATE budget
 * from {@link HTTP_TIMEOUT_MS}. WHY split (FE2e class fix): a large body (drained
 * `graph_view` at corpus scale) legitimately streams for many seconds, and a
 * momentarily busy main thread (a concurrent graph build) can defer the consumer
 * mid-stream. Under the OLD single `AbortSignal.timeout(10s)` that arriving body
 * got aborted and — because the abort landed inside `res.json()` — was mislabeled
 * a `decode` "malformed JSON". A slow consumer must NEVER manufacture a decode
 * error: headers-in restarts the clock with this generous budget, and an abort
 * during the read is reported as the honest `network` timeout it is. Parsing runs
 * on the already-buffered string, so JSON.parse only ever fails on REAL syntax.
 */
export const HTTP_BODY_TIMEOUT_MS = 30_000;

/**
 * True when running inside the Tauri shell — i.e. when the IPC leg can actually
 * CARRY a call.
 *
 * The probe is a CALLABLE `__TAURI_INTERNALS__.invoke`, not the presence of the
 * global's name. WHY the stronger test: key presence is satisfied by any object
 * that happens to bear the name — an e2e shell bridge, a half-initialised
 * webview, a page-context stub — and the client then latches the IPC leg for
 * its whole lifetime. Measured consequence: `client.search` rejects
 * `invoke hylla_search failed` having issued NO HTTP request at all, which
 * reads as a dead backend rather than as a transport that was never there.
 * `invoke` is what the leg calls, so `invoke` is what decides the leg.
 *
 * Guarded for a `globalThis` with no such key rather than assuming a DOM
 * `window`, so it is safe to call under node.
 */
export function isTauriRuntime(): boolean {
  if (typeof globalThis === "undefined") return false;
  const internals = (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
  return (
    typeof internals === "object" &&
    internals !== null &&
    typeof (internals as { invoke?: unknown }).invoke === "function"
  );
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
  return typeof fromEnv === "string" && fromEnv.length > 0
    ? fromEnv
    : DEFAULT_FE_API_URL;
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
 * A `204 No Content` (or otherwise empty) body parses to `null as T` rather than
 * a decode error — an empty body is the success signal, not malformed JSON.
 *
 * TWO-PHASE deadline (FE2e): ONE `AbortController` with a CONNECT timer
 * ({@link HTTP_TIMEOUT_MS}) guarding time-to-headers; once headers arrive the
 * connect timer is cleared and a BODY timer ({@link HTTP_BODY_TIMEOUT_MS}) is
 * armed for the read. The body is buffered as text (abort here = honest
 * `network` timeout) THEN `JSON.parse`d off the buffered string — so a slow/
 * aborted consumer can never masquerade as a `decode` "malformed JSON"; only a
 * genuine syntax error is.
 *
 * `timeoutMs` replaces the connect deadline for a call whose reply only comes
 * when its work is done (an ingest): its headers arrive at the end, so a
 * read-sized deadline would cut it off mid-run.
 *
 * @typeParam T the decoded response shape (caller-asserted against the Rust DTO)
 */
export async function httpRequest<T>(
  baseUrl: string,
  path: string,
  opts?: {
    query?: HttpQuery;
    body?: unknown;
    method?: "GET" | "POST" | "DELETE";
    timeoutMs?: number;
  },
): Promise<T> {
  const connectMs = opts?.timeoutMs ?? HTTP_TIMEOUT_MS;
  const url = new URL(path, baseUrl);
  if (opts?.query) {
    for (const [k, v] of Object.entries(opts.query)) {
      if (v !== undefined) url.searchParams.set(k, v);
    }
  }
  const hasBody = opts?.body !== undefined;
  const method = opts?.method ?? (hasBody ? "POST" : "GET");

  // ONE controller drives BOTH phases; the timer is retargeted headers-in.
  const ac = new AbortController();
  let timer = setTimeout(() => ac.abort(), connectMs);
  let res: Response;
  try {
    res = await fetch(url, {
      method,
      headers: hasBody ? { "content-type": "application/json" } : undefined,
      body: hasBody ? JSON.stringify(opts?.body) : undefined,
      signal: ac.signal,
    });
  } catch (cause) {
    clearTimeout(timer);
    // Aborted ⇒ the connect deadline tripped (no response); else a real fetch
    // throw (offline / refused). Either way no body arrived → `network` kind.
    const timedOut = ac.signal.aborted;
    const reason = timedOut ? `timed out after ${connectMs}ms` : "failed";
    throw new HyllaClientError(
      "network",
      `request to ${url.pathname} ${reason}`,
      { cause, timeoutMs: timedOut ? connectMs : undefined },
    );
  }
  // Headers arrived: retire the connect deadline, arm the (generous) body budget.
  clearTimeout(timer);
  timer = setTimeout(() => ac.abort(), HTTP_BODY_TIMEOUT_MS);
  try {
    if (!res.ok) {
      const detail = await res.text().catch(() => "");
      throw new HyllaClientError(
        "http",
        `${res.status} ${url.pathname}: ${detail}`,
        {
          status: res.status,
          body: wireErrorBody(detail),
          detail,
        },
      );
    }
    let text: string;
    try {
      text = await res.text();
    } catch (cause) {
      // The read was aborted (body budget) or the stream broke — a transport
      // failure, NEVER a decode error (the class fix: a starved body-read must
      // not surface as "malformed JSON").
      const reason = ac.signal.aborted
        ? `timed out after ${HTTP_BODY_TIMEOUT_MS}ms`
        : "failed";
      throw new HyllaClientError(
        "network",
        `body read from ${url.pathname} ${reason}`,
        { cause, responded: true },
      );
    }
    // Empty body (204 / harness routes) is a success signal, not JSON.
    if (text === "") return null as T;
    try {
      return JSON.parse(text) as T;
    } catch (cause) {
      // Buffered string ⇒ this is a REAL syntax error, not a torn stream.
      throw new HyllaClientError(
        "decode",
        `malformed JSON from ${url.pathname}`,
        { cause },
      );
    }
  } finally {
    clearTimeout(timer);
  }
}

/**
 * {@link httpRequest}'s twin for a body that is bytes, not JSON: the same
 * connect and body deadlines, and the same typed failures.
 */
export async function httpBytes(
  baseUrl: string,
  path: string,
  query: HttpQuery,
): Promise<ArrayBuffer> {
  const url = new URL(path, baseUrl);
  for (const [k, v] of Object.entries(query)) {
    if (v !== undefined) url.searchParams.set(k, v);
  }
  const ac = new AbortController();
  let timer = setTimeout(() => ac.abort(), HTTP_TIMEOUT_MS);
  let res: Response;
  try {
    res = await fetch(url, { signal: ac.signal });
  } catch (cause) {
    clearTimeout(timer);
    const timedOut = ac.signal.aborted;
    const reason = timedOut ? `timed out after ${HTTP_TIMEOUT_MS}ms` : "failed";
    throw new HyllaClientError(
      "network",
      `request to ${url.pathname} ${reason}`,
      { cause, timeoutMs: timedOut ? HTTP_TIMEOUT_MS : undefined },
    );
  }
  clearTimeout(timer);
  timer = setTimeout(() => ac.abort(), HTTP_BODY_TIMEOUT_MS);
  try {
    if (!res.ok) {
      const detail = await res.text().catch(() => "");
      const body = wireErrorBody(detail);
      throw new HyllaClientError(
        "http",
        body?.error ?? `${res.status} ${url.pathname}: ${detail}`,
        { status: res.status, body, detail },
      );
    }
    try {
      return await res.arrayBuffer();
    } catch (cause) {
      throw new HyllaClientError(
        "network",
        `body read from ${url.pathname} failed`,
        { cause, responded: true },
      );
    }
  } finally {
    clearTimeout(timer);
  }
}

/**
 * {@link httpRequest}'s twin for a body that is BYTES and an answer that is
 * JSON: one part of a file sent to the devserver. A refusal's message is the
 * backend's own `error` words, with the whole object on `body`.
 */
export async function httpPostBytes<T>(
  baseUrl: string,
  path: string,
  query: HttpQuery,
  bytes: Uint8Array<ArrayBuffer>,
  timeoutMs: number = HTTP_TIMEOUT_MS,
): Promise<T> {
  const url = new URL(path, baseUrl);
  for (const [k, v] of Object.entries(query)) {
    if (v !== undefined) url.searchParams.set(k, v);
  }
  const ac = new AbortController();
  let timer = setTimeout(() => ac.abort(), timeoutMs);
  let res: Response;
  try {
    res = await fetch(url, {
      method: "POST",
      headers: { "content-type": "application/octet-stream" },
      body: bytes,
      signal: ac.signal,
    });
  } catch (cause) {
    clearTimeout(timer);
    const reason = ac.signal.aborted
      ? `timed out after ${timeoutMs}ms`
      : "failed";
    throw new HyllaClientError(
      "network",
      `request to ${url.pathname} ${reason}`,
      { cause, timeoutMs: ac.signal.aborted ? timeoutMs : undefined },
    );
  }
  clearTimeout(timer);
  timer = setTimeout(() => ac.abort(), HTTP_BODY_TIMEOUT_MS);
  try {
    const text = await res.text().catch((cause: unknown) => {
      throw new HyllaClientError(
        "network",
        `body read from ${url.pathname} failed`,
        { cause, responded: true },
      );
    });
    if (!res.ok) {
      const body = wireErrorBody(text);
      throw new HyllaClientError(
        "http",
        body?.error ?? `${res.status} ${url.pathname}: ${text}`,
        { status: res.status, body, detail: text },
      );
    }
    try {
      return JSON.parse(text) as T;
    } catch (cause) {
      throw new HyllaClientError(
        "decode",
        `malformed JSON from ${url.pathname}`,
        {
          cause,
        },
      );
    }
  } finally {
    clearTimeout(timer);
  }
}

/**
 * {@link tauriInvoke} for a command whose argument is raw BYTES, with what
 * they are named in `headers`: the webview and the phone's link both carry
 * them without turning them into a JSON array.
 */
export async function tauriInvokeRaw<T>(
  command: string,
  bytes: Uint8Array<ArrayBuffer>,
  headers: Record<string, string>,
  timeoutMs: number = HTTP_TIMEOUT_MS,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(
      () =>
        reject(
          new HyllaClientError(
            "tauri",
            `invoke ${command} timed out after ${timeoutMs}ms`,
            { timeoutMs },
          ),
        ),
      timeoutMs,
    );
  });
  try {
    return await Promise.race([
      invoke<T>(command, bytes, { headers }),
      deadline,
    ]);
  } catch (cause) {
    throw invokeFailure(cause);
  } finally {
    clearTimeout(timer);
  }
}

/**
 * What a call says when the phone's link to its desktop is away: the link
 * band's own words (`STOPPED_TITLE` in `src/mobile/PhoneDesktop.tsx`).
 */
export const LINK_DOWN = "Can't reach the computer";

/** A rejection nobody worded: the words say so, and `cause` keeps the rest. */
const UNWORDED = "That did not work, and the app could not say why";

/**
 * An `invoke` rejection as the typed error. The backend's own words are kept;
 * a dropped phone link and a rejection carrying no words get plain ones, since
 * a command name in a banner tells the reader nothing they can act on.
 */
function invokeFailure(cause: unknown): HyllaClientError {
  // A timeout already IS the typed error — re-raise as-is, never re-wrap.
  if (cause instanceof HyllaClientError) return cause;
  const body = wireErrorBody(cause);
  const message =
    body?.error ??
    (typeof cause === "string"
      ? cause
      : isLinkFailure(cause)
        ? LINK_DOWN
        : cause instanceof BoardTransferError && cause.message.trim()
          ? cause.message
          : UNWORDED);
  return new HyllaClientError("tauri", message, { cause, body });
}

/**
 * Low-level Tauri command call. Wraps an `invoke` rejection (the backend
 * `FeError` display string crosses the IPC boundary as a plain string) into a
 * `kind: "tauri"` {@link HyllaClientError}, so both legs raise the SAME typed
 * error type to `client.ts`.
 *
 * HARD DEADLINE (mirrors the HTTP leg, {@link HTTP_TIMEOUT_MS}): the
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
  if (command === "hylla_kanban_board_since" && boardUsesPhoneLink()) {
    try {
      return await invoke<T>(command, args);
    } catch (cause) {
      throw invokeFailure(cause);
    }
  }
  return watchedTauriInvoke<T>(command, args, timeoutMs).answer;
}

/**
 * {@link tauriInvoke} as `answer`, with `settled` for when the `invoke`
 * itself ends, answered or refused. The deadline stops the wait, never the
 * call: on the phone's link a call given up on can still be running, so a
 * caller that counts calls still running waits for `settled`, which never
 * rejects. It carries what the call ended with, so a caller whose wait ran
 * out can still use a late payload.
 */
export function watchedTauriInvoke<T>(
  command: string,
  args?: Record<string, unknown>,
  timeoutMs: number = HTTP_TIMEOUT_MS,
): { answer: Promise<T>; settled: Promise<InvokeOutcome<T>> } {
  return watchedTauriCall(command, () => invoke<T>(command, args), timeoutMs);
}

/** One deadline covers a complete read, even when it needs several commands. */
export function watchedTauriCall<T>(
  command: string,
  run: () => Promise<T>,
  timeoutMs: number = HTTP_TIMEOUT_MS,
): { answer: Promise<T>; settled: Promise<InvokeOutcome<T>> } {
  let call: Promise<T>;
  try {
    call = run();
  } catch (cause) {
    call = Promise.reject(cause);
  }
  return {
    answer: raced(call, command, timeoutMs),
    settled: call.then(
      (value): InvokeOutcome<T> => ({ ok: true, value }),
      (cause): InvokeOutcome<T> => ({ ok: false, error: invokeFailure(cause) }),
    ),
  };
}

/** What an `invoke` ended with: its payload, or its failure as the typed error. */
export type InvokeOutcome<T> =
  | { ok: true; value: T }
  | { ok: false; error: HyllaClientError };

async function raced<T>(
  call: Promise<T>,
  command: string,
  timeoutMs: number,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(
      () =>
        reject(
          new HyllaClientError(
            "tauri",
            `invoke ${command} timed out after ${timeoutMs}ms`,
            { timeoutMs },
          ),
        ),
      timeoutMs,
    );
  });
  try {
    return await Promise.race([call, deadline]);
  } catch (cause) {
    throw invokeFailure(cause);
  } finally {
    clearTimeout(timer);
  }
}
