import { RemoteError } from "@/lib/remote/rpcClient";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createHyllaClient } from "./client";
import {
  DEFAULT_FE_API_URL,
  HTTP_BODY_TIMEOUT_MS,
  HTTP_TIMEOUT_MS,
  HyllaClientError,
  httpRequest,
  LINK_DOWN,
  tauriInvoke,
  tauriInvokeRaw,
} from "./transport";

// Stub the v2 IPC bridge so the `invoke` leg is drivable under vitest's node env
// (no Tauri runtime); the timeout race is pure timer logic, no DOM.
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

/**
 * Direct coverage for the browser HTTP leg the settings e2e cannot reach: the
 * FE4b harness e2e forces the Tauri `invoke` leg (installs `__TAURI_INTERNALS__`
 * so `isTauriRuntime()` is true and the mock's own `fetch` bridges to the
 * backend), so `httpRequest`'s `method:"DELETE"` + `204 → null` branches — the
 * exact bytes `harnessDelete`/`harnessUpsert` drive in a real browser — are
 * tsc-checked but never RUNTIME-exercised there. These offline cases (fetch
 * stubbed) lock that branch so a regression in method inference or the 204 path
 * fails a unit test, not silently in prod. `client.test.ts`'s live suite already
 * covers the wire-shape + trust legs; this file is the transport-primitive lock.
 */
/**
 * Pins the leg the whole FE hangs off, by EFFECT rather than by predicate: each
 * case asserts WHICH WIRE the client drove, so weakening the detection kills
 * the leg assertion rather than a setup line.
 *
 * WHY a name-presence probe is not enough, reproduced in a booted page under
 * Vite dev against the live devserver: with `__TAURI_INTERNALS__` set to a bare
 * object carrying no `invoke`, `client.search` rejected
 * `invoke hylla_search failed` with ZERO HTTP requests issued — a live backend
 * two lines of JSON away, never dialled.
 */
describe("isTauriRuntime leg selection", () => {
  const KEY = "__TAURI_INTERNALS__";
  afterEach(() => {
    delete (globalThis as Record<string, unknown>)[KEY];
  });

  /** Observes the leg by EFFECT — which wire the client actually drove. */
  async function legTaken(
    client: ReturnType<typeof createHyllaClient>,
  ): Promise<"http" | "tauri"> {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValue(new Response("[]", { status: 200 }));
    vi.mocked(invoke).mockResolvedValue([]);
    await client.listArtifacts();
    const used = fetchSpy.mock.calls.length > 0 ? "http" : "tauri";
    vi.restoreAllMocks();
    vi.mocked(invoke).mockReset();
    return used;
  }

  it("with no injected global the client drives HTTP, never invoke", async () => {
    expect(await legTaken(createHyllaClient())).toBe("http");
  });

  it("once the shell injects a callable invoke the client drives invoke", async () => {
    (globalThis as Record<string, unknown>)[KEY] = { invoke: () => {} };
    expect(await legTaken(createHyllaClient())).toBe("tauri");
  });

  // The three shapes that bear the name without being able to carry a call.
  // Each is a real page state: a bridge that only stubbed `metadata`, a global
  // written before the runtime filled it, a key cleared to a placeholder.
  it.each([
    ["a bare object", {}],
    ["metadata but no invoke", { metadata: { currentWindow: { label: "x" } } }],
    ["a non-callable invoke", { invoke: "not-a-function" }],
    ["null", null],
  ])("a global carrying %s still drives HTTP", async (_shape, value) => {
    (globalThis as Record<string, unknown>)[KEY] = value;
    expect(await legTaken(createHyllaClient())).toBe("http");
  });

  it("an explicit transport overrides detection", async () => {
    (globalThis as Record<string, unknown>)[KEY] = { invoke: () => {} };
    const pinned = createHyllaClient({
      transport: { kind: "http", baseUrl: DEFAULT_FE_API_URL },
    });
    expect(await legTaken(pinned)).toBe("http");
  });
});

/**
 * An ingest answers only when it is done, so it waits the declared
 * `ingest.wait`, never the read deadline — on both legs.
 */
describe("ingestStart waits the declared time (offline)", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.mocked(invoke).mockReset();
    vi.useRealTimers();
  });

  const REQUEST = {
    repo: "/work/r",
    artifact: { artifact_id: "r", branch: "main" },
    version: "0.0.0",
    artifact_type: "code",
    prompt_profile: "default",
    ignore: [],
  };
  const SUMMARY = { nodes_written: 7 };

  /** A fetch that answers `/ingest` only after `delayMs`, honouring abort. */
  function slowFetch(delayMs: number) {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      (_input, init) =>
        new Promise<Response>((resolve, reject) => {
          const t = setTimeout(
            () => resolve(new Response(JSON.stringify(SUMMARY))),
            delayMs,
          );
          init?.signal?.addEventListener("abort", () => {
            clearTimeout(t);
            reject(new DOMException("aborted", "AbortError"));
          });
        }),
    );
  }

  it("HTTP: an ingest slower than the read deadline still lands", async () => {
    vi.useFakeTimers();
    slowFetch(HTTP_TIMEOUT_MS * 3);
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: DEFAULT_FE_API_URL },
    });
    const p = client.ingestStart(REQUEST as never, HTTP_TIMEOUT_MS * 6);
    await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS * 3);
    await expect(p).resolves.toEqual(SUMMARY);
  });

  it("HTTP: the declared wait fires, typed with the wait it gave up at", async () => {
    vi.useFakeTimers();
    slowFetch(60_000);
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: DEFAULT_FE_API_URL },
    });
    const p = client.ingestStart(REQUEST as never, 2_000);
    const assertion = expect(p).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "network",
      timeoutMs: 2_000,
      message: "request to /ingest timed out after 2000ms",
    });
    await vi.advanceTimersByTimeAsync(2_000);
    await assertion;
  });

  it("IPC: the declared wait replaces the read deadline", async () => {
    vi.useFakeTimers();
    vi.mocked(invoke).mockReturnValue(
      new Promise((resolve) =>
        setTimeout(() => resolve(SUMMARY), HTTP_TIMEOUT_MS * 3),
      ),
    );
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const landed = client.ingestStart(REQUEST as never, HTTP_TIMEOUT_MS * 6);
    await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS * 3);
    await expect(landed).resolves.toEqual(SUMMARY);

    vi.mocked(invoke).mockReturnValue(new Promise<never>(() => {}));
    const stuck = client.ingestStart(REQUEST as never, 2_000);
    const assertion = expect(stuck).rejects.toMatchObject({
      kind: "tauri",
      timeoutMs: 2_000,
    });
    await vi.advanceTimersByTimeAsync(2_000);
    await assertion;
  });

  it("a read keeps the read deadline and marks its timeout", async () => {
    vi.useFakeTimers();
    slowFetch(60_000);
    const p = httpRequest(DEFAULT_FE_API_URL, "/graph_head");
    const assertion = expect(p).rejects.toMatchObject({
      timeoutMs: HTTP_TIMEOUT_MS,
    });
    await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
    await assertion;
  });
});

describe("httpRequest transport primitive (offline)", () => {
  afterEach(() => vi.restoreAllMocks());

  const BASE = "http://127.0.0.1:4952";

  /** Captures the single fetch call so method/url/body are assertable. */
  function stubFetch(res: Response): () => Request {
    let seen: Request | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      seen = new Request(input as RequestInfo, init);
      return res;
    });
    return () => {
      if (!seen) throw new Error("fetch was never called");
      return seen;
    };
  }

  it("DELETE with a query and no body returns null on 204 (harnessDelete path)", async () => {
    const req = stubFetch(new Response(null, { status: 204 }));
    const out = await httpRequest<null>(BASE, "/harness", {
      method: "DELETE",
      query: { prefix: "codex" },
    });
    // 204 → null (empty body is the success signal, never a decode error).
    expect(out).toBeNull();
    const sent = req();
    expect(sent.method).toBe("DELETE");
    // Explicit method override wins even though there is no body (would else
    // infer GET) — and the query rides on the URL, not a body.
    expect(new URL(sent.url).searchParams.get("prefix")).toBe("codex");
    expect(sent.headers.get("content-type")).toBeNull();
  });

  it("POST body infers method and returns null on 204 (harnessUpsert path)", async () => {
    const req = stubFetch(new Response(null, { status: 204 }));
    const out = await httpRequest<null>(BASE, "/harness", {
      body: { prefix: "codex" },
    });
    expect(out).toBeNull();
    const sent = req();
    // body present + no explicit method ⇒ POST JSON.
    expect(sent.method).toBe("POST");
    expect(sent.headers.get("content-type")).toBe("application/json");
    expect(await sent.text()).toBe('{"prefix":"codex"}');
  });

  it("a torn body-read (headers ok) is a NETWORK error, never a decode 'malformed JSON'", async () => {
    // FE2e class fix: headers arrived (res.ok), but the body read rejects — a
    // starved/aborted stream, NOT bad syntax. It MUST surface as `network` with a
    // "body read" message and MUST NOT be mislabeled `decode`/"malformed JSON".
    const torn = new Error("The user aborted a request.");
    const fake = {
      ok: true,
      status: 200,
      text: () => Promise.reject(torn),
    } as unknown as Response;
    vi.spyOn(globalThis, "fetch").mockResolvedValue(fake);
    const err = await httpRequest<unknown>(BASE, "/graph_head").catch(
      (e: unknown) => e,
    );
    expect(err).toBeInstanceOf(HyllaClientError);
    expect((err as HyllaClientError).kind).toBe("network");
    expect((err as HyllaClientError).message).toContain("body read");
    expect((err as HyllaClientError).message).not.toContain("malformed JSON");
    expect((err as HyllaClientError).cause).toBe(torn);
    // The body budget is a SEPARATE, more generous deadline than the connect one —
    // a legitimately slow corpus-scale body stream is not held to the connect cap.
    expect(HTTP_BODY_TIMEOUT_MS).toBeGreaterThan(HTTP_TIMEOUT_MS);
  });

  it("a genuine JSON syntax error (buffered body) is still a decode error", async () => {
    // Positive control for the class fix: with the body fully buffered, only REAL
    // malformed JSON reaches the decode branch — the two failure modes stay distinct.
    stubFetch(new Response("{ not: json", { status: 200 }));
    const err = await httpRequest<unknown>(BASE, "/graph_head").catch(
      (e: unknown) => e,
    );
    expect(err).toBeInstanceOf(HyllaClientError);
    expect((err as HyllaClientError).kind).toBe("decode");
    expect((err as HyllaClientError).message).toContain("malformed JSON");
  });

  it("maps a non-2xx DELETE to a typed http error carrying the status", async () => {
    stubFetch(new Response("no such prefix", { status: 404 }));
    // 404 (absent prefix) → fail-loud typed error, never a swallowed no-op.
    await expect(
      httpRequest<null>(BASE, "/harness", {
        method: "DELETE",
        query: { prefix: "ghost" },
      }),
    ).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "http",
      status: 404,
    });
    await expect(
      httpRequest<null>(BASE, "/harness", {
        method: "DELETE",
        query: { prefix: "ghost" },
      }),
    ).rejects.toBeInstanceOf(HyllaClientError);
  });
});

/**
 * The `invoke` leg's hard deadline (DL-27 F1, mirror of the HTTP timeout). A
 * hung Tauri command must reject as a typed `kind: "tauri"` error rather than
 * pend forever and latch a poller's `inFlight` guard — the exact wedge the
 * browser HTTP leg already defends. Fake timers drive the race deterministically.
 */
describe("tauriInvoke deadline (offline)", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  it("rejects with a typed tauri timeout when invoke never settles", async () => {
    vi.useFakeTimers();
    // A command whose IPC reply never arrives (wedged backend thread).
    vi.mocked(invoke).mockReturnValue(new Promise<never>(() => {}));

    const p = tauriInvoke("hylla_workflow_events", undefined, 5_000);
    const assertion = expect(p).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "tauri",
      message: expect.stringContaining("timed out after 5000ms"),
    });
    // Trip the deadline; advanceTimersByTimeAsync also flushes the race microtask.
    await vi.advanceTimersByTimeAsync(5_000);
    await assertion;
  });

  it("resolves the invoke value when it settles before the deadline (no timeout)", async () => {
    vi.useFakeTimers();
    vi.mocked(invoke).mockResolvedValue({ items: [], truncated: false });

    const out = await tauriInvoke<{ items: unknown[]; truncated: boolean }>(
      "hylla_workflow_events",
    );
    expect(out).toEqual({ items: [], truncated: false });
    // Deadline default = the shared HTTP budget (single source of truth).
    expect(HTTP_TIMEOUT_MS).toBe(10_000);
    // The timer was cleared on the fast path — no pending handle fires late.
    await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
  });

  it("wraps a plain-string invoke rejection as a typed tauri error", async () => {
    vi.mocked(invoke).mockRejectedValue("FeError: no such workflow");

    await expect(tauriInvoke("hylla_workflow_events")).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "tauri",
      message: "FeError: no such workflow",
      body: undefined,
    });
  });

  // On the phone every desktop command rides the paired link, and a drop
  // rejects the call with the link's own error object, not a backend string.
  it("a call the link dropped says in plain words that the desktop is away", async () => {
    const drops = [
      new RemoteNotConnected("hylla_kanban_board_mark"),
      new RemoteError("disconnected", "link to the desktop failed"),
    ];
    for (const drop of drops) {
      vi.mocked(invoke).mockRejectedValue(drop);
      await expect(
        tauriInvoke("hylla_kanban_board_mark"),
      ).rejects.toMatchObject({
        kind: "tauri",
        message: LINK_DOWN,
        cause: drop,
      });
      await expect(
        tauriInvokeRaw("hylla_attachment_save", new Uint8Array(1), {}),
      ).rejects.toMatchObject({ kind: "tauri", message: LINK_DOWN });
    }
  });

  it("no rejection ever surfaces as the bare `invoke <command> failed`", async () => {
    vi.mocked(invoke).mockRejectedValue(new Error("an internal failure"));
    const said = await tauriInvoke<string>("hylla_kanban_board_mark").catch(
      (e: Error) => e.message,
    );
    expect(said).not.toMatch(/invoke|hylla_/);
    expect(said.length).toBeGreaterThan(0);
  });

  it("carries a structured rejection as its message and typed body", async () => {
    const body = { error: "Hylla cannot parse 1 file.", unparseable: {} };
    // The desktop rejects with the object; the phone relay with its JSON text.
    for (const rejection of [body, JSON.stringify(body)]) {
      vi.mocked(invoke).mockRejectedValue(rejection);
      await expect(tauriInvoke("hylla_ingest_start")).rejects.toMatchObject({
        kind: "tauri",
        message: body.error,
        body,
      });
    }
  });
});

describe("http error body", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("parses a JSON error body into typed data and leaves prose alone", async () => {
    const body = { error: "refused", unparseable: { formats: [] } };
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(JSON.stringify(body), { status: 400 }),
    );
    await expect(
      httpRequest<unknown>(DEFAULT_FE_API_URL, "/ingest", { body: {} }),
    ).rejects.toMatchObject({ kind: "http", status: 400, body });

    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response("plain words", { status: 500 }),
    );
    await expect(
      httpRequest<unknown>(DEFAULT_FE_API_URL, "/ingest", { body: {} }),
    ).rejects.toMatchObject({ kind: "http", body: undefined });
  });
});
