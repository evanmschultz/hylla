import { afterEach, describe, expect, it, vi } from "vitest";
import { httpRequest, HyllaClientError } from "./transport";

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
    const out = await httpRequest<null>(BASE, "/harness", { body: { prefix: "codex" } });
    expect(out).toBeNull();
    const sent = req();
    // body present + no explicit method ⇒ POST JSON.
    expect(sent.method).toBe("POST");
    expect(sent.headers.get("content-type")).toBe("application/json");
    expect(await sent.text()).toBe('{"prefix":"codex"}');
  });

  it("maps a non-2xx DELETE to a typed http error carrying the status", async () => {
    stubFetch(new Response("no such prefix", { status: 404 }));
    // 404 (absent prefix) → fail-loud typed error, never a swallowed no-op.
    await expect(
      httpRequest<null>(BASE, "/harness", { method: "DELETE", query: { prefix: "ghost" } }),
    ).rejects.toMatchObject({ name: "HyllaClientError", kind: "http", status: 404 });
    await expect(
      httpRequest<null>(BASE, "/harness", { method: "DELETE", query: { prefix: "ghost" } }),
    ).rejects.toBeInstanceOf(HyllaClientError);
  });
});
