import { type APIRequestContext, expect, test } from "./protocol-capture";

/**
 * The devserver CORS gate, at REQUEST level against the LIVE backend on
 * 127.0.0.1:4952 (HYLLA.md §9 — never a binding-less build).
 *
 * `127.0.0.1:4952` is reachable from any page open in the developer's own
 * browser, and `/trust_set` on that router is the gate deciding what an editing
 * agent may touch. The gate refuses a mutating method carrying a foreign
 * `Origin` with 403 BEFORE routing.
 *
 * Uses `request` (APIRequestContext), never `page` — `page.route` shims cannot
 * intercept it, and only a raw request can set an arbitrary `Origin`.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const BASE = `http://${BACKEND}`;

/** A page the developer did not open on purpose. */
const FOREIGN = "http://evil.invalid";
/** The Playwright `baseURL` origin, allowed with no declaration. */
const ALLOWED = "http://localhost:1420";

type Probe = {
  readonly name: string;
  readonly method: "POST" | "DELETE";
  readonly path: string;
  /** Present = a body route; absent = a query-only route. */
  readonly body?: string;
};

/**
 * Every MUTATING route on the devserver router, each carrying an input the route
 * REJECTS BEFORE ANY WRITE — the e2e corpus and settings.db are shared and
 * mutable under `fullyParallel`, so a probe that succeeded here would become
 * another spec's scheduling-decided failure.
 *
 * The mechanism is NOT uniform. The five BODY routes send malformed JSON. The
 * four query-only DELETEs take a `Query` extractor and no body extractor, so a
 * malformed body is IGNORED and a valid query string would execute a real
 * settings.db delete — for those the rejected input is an OMITTED required query
 * parameter, refused by axum before the handler body runs.
 */
const MUTATING: readonly Probe[] = [
  { name: "POST /ingest", method: "POST", path: "/ingest", body: "{" },
  { name: "POST /trust_set", method: "POST", path: "/trust_set", body: "{" },
  { name: "POST /harness", method: "POST", path: "/harness", body: "{" },
  { name: "POST /prompt", method: "POST", path: "/prompt", body: "{" },
  {
    name: "POST /model_settings",
    method: "POST",
    path: "/model_settings",
    body: "{",
  },
  { name: "DELETE /harness", method: "DELETE", path: "/harness" },
  { name: "DELETE /prompt", method: "DELETE", path: "/prompt" },
  { name: "DELETE /model_settings", method: "DELETE", path: "/model_settings" },
  { name: "DELETE /routes", method: "DELETE", path: "/routes" },
];

/** Sends `probe` with `origin` omitted entirely when undefined. */
async function send(request: APIRequestContext, probe: Probe, origin?: string) {
  const headers: Record<string, string> = {};
  if (probe.body !== undefined) headers["content-type"] = "application/json";
  if (origin !== undefined) headers.origin = origin;
  return request.fetch(`${BASE}${probe.path}`, {
    method: probe.method,
    headers,
    data: probe.body,
    failOnStatusCode: false,
  });
}

for (const probe of MUTATING) {
  /**
   * DIFFERENTIAL: the same request three times, differing ONLY in `Origin`. No
   * per-route status table, so an axum bump moving a rejection from 400 to 422
   * moves both non-403 arms together and cannot red a CORRECT gate, while the
   * below-500 bound still catches a gate that broke the handler.
   */
  test(`${probe.name} refuses a foreign Origin and is otherwise unchanged`, async ({
    request,
  }) => {
    const foreign = await send(request, probe, FOREIGN);
    expect(foreign.status(), `${probe.name} from ${FOREIGN}`).toBe(403);

    const allowed = await send(request, probe, ALLOWED);
    const absent = await send(request, probe);

    expect(allowed.status(), `${probe.name} allowed vs no-Origin`).toBe(
      absent.status(),
    );
    expect(
      allowed.status(),
      `${probe.name} allowed must not be refused`,
    ).not.toBe(403);
    expect(
      allowed.status(),
      `${probe.name} allowed must not break the handler`,
    ).toBeLessThan(500);
  });
}

/**
 * THE GATE RANGES OVER METHOD, NOT PATH. A middleware keyed on a list of
 * mutating paths passes every other assertion in this file while leaving the
 * three POST-verb reads and every route added later ungated; only a path no list
 * can contain distinguishes the two. A path-keyed gate answers 404 or 405 here.
 */
test("cors: a foreign-Origin POST to an UNREGISTERED path is 403, never 404/405", async ({
  request,
}) => {
  const res = await request.fetch(`${BASE}/no_such_route`, {
    method: "POST",
    headers: { origin: FOREIGN, "content-type": "application/json" },
    data: "{}",
    failOnStatusCode: false,
  });
  expect(res.status()).toBe(403);
});

/**
 * READS STAY WIDE, and the lock is narrow on purpose: `/artifacts` only. The
 * wide GET reads served by `trust_list` and `node_detail` are a DECLARED
 * RESIDUAL owned by CORS-B2, deliberately not locked here so a later droplet can
 * narrow them without first repealing an acceptance clause.
 */
test("cors: a safe method with a foreign Origin still answers 200 with ACAO", async ({
  request,
}) => {
  const res = await request.fetch(`${BASE}/artifacts`, {
    headers: { origin: FOREIGN },
    failOnStatusCode: false,
  });
  expect(res.status()).toBe(200);
  expect(res.headers()["access-control-allow-origin"]).toBeTruthy();
});

/**
 * ABSENT ORIGIN IS NEVER REFUSED — every non-browser caller keeps working, and a
 * browser cannot omit `Origin` on a cross-origin mutation, so absence is not a
 * bypass a page can mint. Absent and unparseable are DIFFERENT inputs.
 */
test("cors: POST /trust_set with NO Origin header is not refused", async ({
  request,
}) => {
  const res = await send(request, {
    name: "trust_set",
    method: "POST",
    path: "/trust_set",
    body: "{",
  });
  expect(res.status()).not.toBe(403);
});

/**
 * A PRESENT value off the allowlist is refused even when it does not decompose.
 * Per Fetch, a non-GET/HEAD request ALWAYS carries `Origin`, and it serializes to
 * literal `null` when the referrer policy downgrades it — which the default
 * `strict-origin-when-cross-origin` does for an https page posting to http
 * loopback. An implementation treating a parse failure as absent-therefore-
 * allowed passes every other assertion here and admits exactly that attack.
 */
test("cors: POST /trust_set carrying the literal Origin: null is refused", async ({
  request,
}) => {
  const res = await request.fetch(`${BASE}/trust_set`, {
    method: "POST",
    headers: { origin: "null", "content-type": "application/json" },
    data: "{",
    failOnStatusCode: false,
  });
  expect(res.status()).toBe(403);
});

/** Preflight from an allowed origin still passes, echoing that EXACT origin. */
test("cors: preflight from an allowed origin answers 204 echoing that origin", async ({
  request,
}) => {
  const res = await request.fetch(`${BASE}/trust_set`, {
    method: "OPTIONS",
    headers: { origin: ALLOWED, "access-control-request-method": "POST" },
    failOnStatusCode: false,
  });
  expect(res.status()).toBe(204);
  expect(res.headers()["access-control-allow-origin"]).toBe(ALLOWED);
  const methods = res.headers()["access-control-allow-methods"] ?? "";
  expect(methods).toContain("POST");
  expect(methods).toContain("DELETE");
});
