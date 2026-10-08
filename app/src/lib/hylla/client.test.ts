import { invoke } from "@tauri-apps/api/core";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";
import { attachmentTrustOf, createHyllaClient } from "./client";
import { HyllaClientError } from "./transport";
import {
  type GraphViewQuery,
  type HarnessProfile,
  type ModelSettingWire,
  type Scope,
  SEEDED_WORKFLOW_EVENT_NAMES,
} from "./types";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const EVENT_RS = path.join(
  HERE,
  "../../../../crates/hylla-workflow/src/event.rs",
);

/**
 * The seed names as the Rust GOLDEN spells them, in golden order.
 *
 * WHY read the file: the golden is the single source of truth for this
 * vocabulary, and a TS copy of it can only ever lag. Every failure mode of the
 * parse throws rather than returning a short list — a silently-empty read would
 * turn this oracle into the thing it replaces.
 */
function readRustGoldenSeedNames(): string[] {
  const src = readFileSync(EVENT_RS, "utf8");
  const block = src.match(
    /const EXPECTED:\s*\[&str;\s*(\d+)\]\s*=\s*\[([\s\S]*?)\];/,
  );
  if (block === null) {
    throw new Error(`no EXPECTED golden array in ${EVENT_RS}`);
  }
  const declared = Number(block[1]);
  const names = [...block[2].matchAll(/"([a-z0-9_]+)"/g)].map((m) => m[1]);
  if (names.length !== declared) {
    throw new Error(
      `golden declares ${declared} names but ${names.length} parsed`,
    );
  }
  return names;
}

// Mock the Tauri IPC bridge so the forced-`tauri` transport arm is exercisable
// under node (vitest) — the module binds `invoke` at import, so the mock must be
// hoisted. Only the workflowEvents tauri test touches it; other legs stub fetch.
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

/**
 * Acceptance (2): the TS wire types serialize BYTE-compatible with serde's
 * external tagging — the load-bearing invariant this seam rests on. A drift in
 * `Scope`'s shape silently mis-routes every scoped read, so we pin the exact
 * bytes offline (no backend needed).
 */
describe("serde wire-shape fidelity", () => {
  it("Scope::Corpus serializes to the bare string tag", () => {
    const corpus: Scope = "Corpus";
    expect(JSON.stringify(corpus)).toBe('"Corpus"');
  });

  it("Scope::Artifact serializes external-tagged with the ArtifactRef payload", () => {
    const scope: Scope = {
      Artifact: { artifact_id: "github.com/me/foo", branch: "main" },
    };
    expect(JSON.stringify(scope)).toBe(
      '{"Artifact":{"artifact_id":"github.com/me/foo","branch":"main"}}',
    );
  });

  it("GraphViewQuery serializes field-for-field as the Rust DTO expects", () => {
    const query: GraphViewQuery = {
      scope: { Artifact: { artifact_id: "github.com/me/foo", branch: "main" } },
      kinds: ["code.Function"],
      include_concept_groups: false,
    };
    expect(JSON.stringify(query)).toBe(
      '{"scope":{"Artifact":{"artifact_id":"github.com/me/foo","branch":"main"}},' +
        '"kinds":["code.Function"],"include_concept_groups":false}',
    );
  });
});

/**
 * Acceptance (c) — DL-27 F2: a trust decision token outside the known set is a
 * typed `decode` {@link HyllaClientError}, NEVER silently `as`-cast into a bogus
 * union member. Offline (fetch stubbed) so the fail-loud path is deterministic.
 */
describe("trust decision fail-loud extraction (offline)", () => {
  afterEach(() => vi.restoreAllMocks());

  const httpClient = createHyllaClient({
    transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
  });

  function stubFetch(body: unknown): void {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(JSON.stringify(body), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );
  }

  it("extracts a valid decision from the `{ decision }` envelope", async () => {
    stubFetch({ decision: "trusted" });
    await expect(httpClient.trustCheck("/w")).resolves.toBe("trusted");
  });

  it("throws a typed decode error on an unexpected decision token", async () => {
    stubFetch({ decision: "bogus" });
    await expect(httpClient.trustCheck("/w")).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "decode",
    });
    await expect(httpClient.trustCheck("/w")).rejects.toBeInstanceOf(
      HyllaClientError,
    );
  });
});

/**
 * Acceptance (K3): the seeded event names are byte-equal to the Rust golden, an
 * unusable `name` is refused loudly at the seam, and both transport arms hit the
 * correct route/command with `run_id` snake_cased + undefined params omitted.
 * Offline (fetch + invoke stubbed at the transport boundary — no real backend).
 */
describe("workflowEvents client seam (offline)", () => {
  /** A valid wire row; each narrowing case overrides only `name`. */
  const WIRE_EVENT = {
    id: "01",
    ts_ms: 1,
    scope: "run",
    run_id: "r",
    workflow: "wf",
    step_key: null,
    name: "run_started",
    payload: {},
    caused_by: null,
  };
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    vi.restoreAllMocks();
    invokeMock.mockReset();
  });

  it("SEEDED_WORKFLOW_EVENT_NAMES equals the Rust golden, in order", () => {
    // The GOLDEN is the source of truth. Restating its contents by hand here is
    // how the list went stale under a test that looked like a guard: the count
    // was pinned, so the drift was locked in rather than caught.
    expect(SEEDED_WORKFLOW_EVENT_NAMES).toEqual(readRustGoldenSeedNames());
  });

  it("passes an unseeded name through — the registry is open", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(
        JSON.stringify({
          items: [{ ...WIRE_EVENT, name: "my_own_event" }],
          truncated: false,
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });
    const page = await client.workflowEvents();
    expect(page.items[0].name).toBe("my_own_event");
  });

  it.each([
    null,
    7,
    "",
  ])("throws a typed decode error on an unusable name (%p)", async (name) => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(
        JSON.stringify({ items: [{ ...WIRE_EVENT, name }], truncated: false }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });
    await expect(client.workflowEvents()).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "decode",
    });
  });

  it("http arm targets GET /workflow_events with snake_case run_id + stringified limit", async () => {
    let captured: URL | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      captured = new URL(String(input));
      return new Response(JSON.stringify({ items: [], truncated: true }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    const page = await client.workflowEvents({
      after: "01HZ",
      runId: "run-7",
      limit: 1,
    });
    expect(captured?.pathname).toBe("/workflow_events");
    expect(captured?.searchParams.get("after")).toBe("01HZ");
    // WHY assert `run_id` not `runId`: the wire is snake_case; a camelCase leak
    // here would silently never filter by run (board fold cross-run collision).
    expect(captured?.searchParams.get("run_id")).toBe("run-7");
    expect(captured?.searchParams.get("limit")).toBe("1");
    // truncated flag typed + surfaced, never dropped.
    expect(page.truncated).toBe(true);
  });

  it("http arm omits every query param when called with no opts", async () => {
    let captured: URL | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      captured = new URL(String(input));
      return new Response(JSON.stringify({ items: [], truncated: false }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await client.workflowEvents();
    expect(captured?.pathname).toBe("/workflow_events");
    // Undefined params dropped, never sent as "" (HttpQuery idiom).
    expect(captured?.search).toBe("");
  });

  it("tauri arm invokes hylla_workflow_events with runId (bridge snake_cases to run_id)", async () => {
    invokeMock.mockResolvedValue({ items: [], truncated: false });
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    const page = await client.workflowEvents({
      after: "a",
      runId: "r",
      limit: 5,
    });
    expect(invokeMock).toHaveBeenCalledWith("hylla_workflow_events", {
      after: "a",
      runId: "r",
      limit: 5,
    });
    expect(page.truncated).toBe(false);
  });
});

/**
 * Acceptance (Em4d): the model-settings client seam dispatches BOTH transport
 * arms to the correct route/command with the frozen wire shape, and a backend
 * 4xx / IPC `Err` surfaces as a typed {@link HyllaClientError} carrying the
 * message — never swallowed (HYLLA.md §9 error-surface rule). Offline (fetch +
 * invoke stubbed at the transport boundary — not a behavioral backend).
 */
describe("modelSettings client seam (offline)", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    vi.restoreAllMocks();
    invokeMock.mockReset();
  });

  const wire: ModelSettingWire = {
    algo_id: "summary",
    setting: {
      model: "openrouter/z-ai/glm-5.3-flash",
      reasoning_effort: "low",
    },
    updated_at: 0,
  };

  // --- http arm --------------------------------------------------------------
  it("http list targets GET /model_settings and returns the drained rows", async () => {
    let captured: { url: URL; method: string } | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      captured = { url: new URL(String(input)), method: init?.method ?? "GET" };
      return new Response(JSON.stringify([wire]), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    const rows = await client.modelSettingsList();
    expect(captured?.url.pathname).toBe("/model_settings");
    expect(captured?.method).toBe("GET");
    expect(rows).toEqual([wire]);
  });

  // A null list is what an empty body or an unknown IPC command yields; the
  // Embedding route panel `.find`s on both lists, so it must be a typed error.
  it.each([
    ["http", "model settings", "modelSettingsList"],
    ["http", "provider settings", "providerSettingsList"],
    ["tauri", "model settings", "modelSettingsList"],
    ["tauri", "provider settings", "providerSettingsList"],
  ] as const)("%s %s list refuses a null body as a typed decode error", async (arm, what, method) => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(null, { status: 200 }),
    );
    invokeMock.mockResolvedValue(null);
    const client = createHyllaClient({
      transport:
        arm === "http"
          ? { kind: "http", baseUrl: "http://127.0.0.1:4952" }
          : { kind: "tauri" },
    });

    const error = await client[method]().catch((e: unknown) => e);
    expect(error).toBeInstanceOf(HyllaClientError);
    expect((error as HyllaClientError).kind).toBe("decode");
    expect((error as HyllaClientError).message).toContain(
      `${what} came back as null, not a list`,
    );
  });

  it("http upsert POSTs the wire body without create_only and resolves on 204", async () => {
    let captured: { url: URL; method: string; body: unknown } | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      captured = {
        url: new URL(String(input)),
        method: init?.method ?? "GET",
        body: JSON.parse(String(init?.body)),
      };
      return new Response(null, { status: 204 });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await expect(client.modelSettingsUpsert(wire)).resolves.toBeUndefined();
    expect(captured?.method).toBe("POST");
    expect(captured?.body).toEqual(wire);
    expect(captured?.url.search).toBe("");
  });

  it("http create POSTs the wire with create_only=true and resolves on 204", async () => {
    let captured: { url: URL; method: string; body: unknown } | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      captured = {
        url: new URL(String(input)),
        method: init?.method ?? "GET",
        body: JSON.parse(String(init?.body)),
      };
      return new Response(null, { status: 204 });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await expect(client.modelSettingsCreate(wire)).resolves.toBeUndefined();
    expect(captured?.method).toBe("POST");
    expect(captured?.body).toEqual(wire);
    expect(captured?.url.pathname).toBe("/model_settings");
    expect(captured?.url.searchParams.get("create_only")).toBe("true");
  });

  it("http upsert surfaces a backend 400 as a typed http error, detail not swallowed", async () => {
    // Fresh Response per call: a Response body stream is single-use, so
    // `mockResolvedValue` would leave the 2nd `.text()` reading empty.
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async () =>
        new Response('unsupported fallback_policy "nope"', { status: 400 }),
    );
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });
    const bad: ModelSettingWire = {
      algo_id: "summary",
      setting: { model: "m", fallback_policy: "nope" },
      updated_at: 0,
    };

    await expect(client.modelSettingsUpsert(bad)).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "http",
      status: 400,
    });
    // Backend detail rides through in the message — surfaced, never swallowed.
    await expect(client.modelSettingsUpsert(bad)).rejects.toThrow(/nope/);
  });

  it("http create surfaces a backend 409 conflict without retrying as upsert", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response('model setting for algo_id "summary" already exists', {
        status: 409,
      }),
    );
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await expect(client.modelSettingsCreate(wire)).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "http",
      status: 409,
    });
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(
      new URL(String(fetchSpy.mock.calls[0]?.[0])).searchParams.get(
        "create_only",
      ),
    ).toBe("true");
  });

  it("http delete sends DELETE /model_settings?algo_id=<id>", async () => {
    let captured: { url: URL; method: string } | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      captured = { url: new URL(String(input)), method: init?.method ?? "GET" };
      return new Response(null, { status: 204 });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await client.modelSettingsDelete("summary");
    expect(captured?.method).toBe("DELETE");
    expect(captured?.url.pathname).toBe("/model_settings");
    expect(captured?.url.searchParams.get("algo_id")).toBe("summary");
  });

  it("http delete surfaces a 404 (absent) as a typed http error, never swallowed", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response('no model setting for algo_id "ghost"', { status: 404 }),
    );
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await expect(client.modelSettingsDelete("ghost")).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "http",
      status: 404,
    });
  });

  // --- tauri arm -------------------------------------------------------------
  it("tauri list invokes hylla_model_settings_list", async () => {
    invokeMock.mockResolvedValue([wire]);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    const rows = await client.modelSettingsList();
    expect(invokeMock).toHaveBeenCalledWith(
      "hylla_model_settings_list",
      undefined,
    );
    expect(rows).toEqual([wire]);
  });

  it("tauri upsert invokes hylla_model_settings_upsert without createOnly", async () => {
    invokeMock.mockResolvedValue(undefined);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await client.modelSettingsUpsert(wire);
    expect(invokeMock).toHaveBeenCalledWith("hylla_model_settings_upsert", {
      setting: wire,
    });
  });

  it("tauri create invokes hylla_model_settings_upsert with createOnly true", async () => {
    invokeMock.mockResolvedValue(undefined);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await client.modelSettingsCreate(wire);
    expect(invokeMock).toHaveBeenCalledWith("hylla_model_settings_upsert", {
      setting: wire,
      createOnly: true,
    });
  });

  it("tauri upsert surfaces a backend IPC Err as a typed tauri error, never swallowed", async () => {
    invokeMock.mockRejectedValue('unsupported fallback_policy "nope"');
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await expect(client.modelSettingsUpsert(wire)).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "tauri",
    });
    await expect(client.modelSettingsUpsert(wire)).rejects.toThrow(/nope/);
  });

  it("tauri create surfaces an atomic conflict IPC Err without retrying as upsert", async () => {
    invokeMock.mockRejectedValue(
      'model setting for algo_id "summary" already exists',
    );
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const result = client.modelSettingsCreate(wire);

    await expect(result).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "tauri",
    });
    await expect(result).rejects.toThrow(/already exists/);
    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(invokeMock).toHaveBeenLastCalledWith("hylla_model_settings_upsert", {
      setting: wire,
      createOnly: true,
    });
  });

  it("tauri delete invokes hylla_model_settings_delete with camelCase algoId (bridge snake_cases)", async () => {
    invokeMock.mockResolvedValue(true);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await client.modelSettingsDelete("summary");
    // WHY assert `algoId` not `algo_id`: the invoke bridge snake_cases named args;
    // sending snake_case here would double-underscore and miss the command param.
    expect(invokeMock).toHaveBeenCalledWith("hylla_model_settings_delete", {
      algoId: "summary",
    });
  });
});

/**
 * D2β-2d: `argv` is a LIST on BOTH legs. A join+shell-split round trip would
 * tear any element containing a space — the exact failure
 * `crates/hylla-harness/src/profile.rs` forbids — so the embedded-space element
 * is the load-bearing assertion (3 elements out, never 4). Also pins the Tauri
 * delete arg key to `name` (v11): that IPC boundary is UNTYPED, so a stale
 * `prefix` key type-checks green and fails only at runtime.
 */
describe("harness v11 wire seam (offline)", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    vi.restoreAllMocks();
    invokeMock.mockReset();
  });

  const profile: HarnessProfile = {
    name: "claude",
    argv: ["claude", "-p", "two words"],
    env: {},
    env_names: ["PATH", "HOME"],
    cwd: null,
    config_dir: "/tmp/cfg",
    mcp_seed: null,
    output_mode: "json",
    timeout_ms: 120_000,
    api_auth_mode: "subscription",
    api_key_env_var: null,
    api_base_url: null,
    updated_at: 0,
  };

  it("http upsert POSTs argv verbatim — embedded space stays ONE element", async () => {
    let body: unknown;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_i, init) => {
      body = JSON.parse(String(init?.body));
      return new Response(null, { status: 204 });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await expect(client.harnessUpsert(profile)).resolves.toBeUndefined();
    expect((body as HarnessProfile).env_names).toEqual(["PATH", "HOME"]);
    const sent = (body as HarnessProfile).argv;
    expect(sent).toEqual(["claude", "-p", "two words"]);
    expect(sent).toHaveLength(3);
    expect(typeof sent).not.toBe("string");
  });

  it("tauri upsert passes argv as an array and delete keys the arg `name`", async () => {
    invokeMock.mockResolvedValue(true);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await client.harnessUpsert(profile);
    expect(invokeMock).toHaveBeenCalledWith("hylla_harness_upsert", {
      profile,
    });
    expect(profile.argv).toHaveLength(3);

    await client.harnessDelete("claude");
    expect(invokeMock).toHaveBeenCalledWith("hylla_harness_delete", {
      name: "claude",
    });
  });
});

/**
 * The Rust `ApiAuthMode` widens by adding a variant; TS cannot be made to
 * notice, so the decoder is the only place a new token is caught. Both
 * directions are the oracle: a LEGAL token must survive, an ILLEGAL one must
 * still throw — admitting the third value may not soften the refusal.
 */
describe("harness auth-mode decode", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    invokeMock.mockReset();
  });

  const row = (mode: string): Record<string, unknown> => ({
    name: "ollama",
    argv: ["ollama", "run"],
    env: {},
    env_names: ["PATH"],
    cwd: null,
    config_dir: "/tmp/cfg",
    mcp_seed: null,
    output_mode: "json",
    timeout_ms: 120_000,
    api_auth_mode: mode,
    api_key_env_var: null,
    api_base_url: "http://127.0.0.1:11434/v1",
    updated_at: 0,
  });

  for (const mode of ["subscription", "api_key", "none"] as const) {
    it(`round-trips the legal token "${mode}"`, async () => {
      invokeMock.mockResolvedValue([row(mode)]);
      const client = createHyllaClient({ transport: { kind: "tauri" } });

      const [got] = await client.harnessList();
      expect(got.api_auth_mode).toBe(mode);
    });
  }

  it("still throws on a token neither side declares", async () => {
    invokeMock.mockResolvedValue([row("oauth2")]);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await expect(client.harnessList()).rejects.toThrow(HyllaClientError);
    await expect(client.harnessList()).rejects.toThrow(/oauth2/);
  });

  it("names every accepted token in the refusal", async () => {
    invokeMock.mockResolvedValue([row("oauth2")]);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await expect(client.harnessList()).rejects.toThrow(/"none"/);
  });

  it("refuses a row carrying no env_names list, naming the row", async () => {
    const { env_names: _dropped, ...bare } = row("none");
    invokeMock.mockResolvedValue([bare]);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await expect(client.harnessList()).rejects.toThrow(/"ollama".*env_names/);
  });
});

/**
 * Acceptance (1): the HTTP transport round-trips `graph_head` + `graph_view`
 * against the LIVE devserver. Env-gated on `VITE_HYLLA_FE_API_URL` — a LOUD
 * skip (never a false PASS) when absent, per HYLLA.md §9 "never a binding-less
 * standalone Vite".
 */
const liveUrl = import.meta.env.VITE_HYLLA_FE_API_URL;
if (!liveUrl) {
  console.warn(
    "[hylla client.test] SKIP live HTTP round-trip: set VITE_HYLLA_FE_API_URL " +
      "to the running devserver (e.g. http://127.0.0.1:4952) to exercise it.",
  );
}

describe.skipIf(!liveUrl)("HTTP transport vs live devserver", () => {
  const client = createHyllaClient({
    transport: { kind: "http", baseUrl: liveUrl as string },
  });

  it("graph_head round-trips typed numeric growth-marker fields", async () => {
    const head = await client.graphHead(null);
    expect(typeof head.node_count).toBe("number");
    expect(typeof head.edge_count).toBe("number");
    expect(typeof head.max_snapshot).toBe("number");
    expect(head.node_count).toBeGreaterThanOrEqual(0);
  });

  it("graph_view round-trips nodes/edges with self-consistent totals", async () => {
    const artifacts = await client.listArtifacts();
    // Prefer a real artifact scope; fall back to Corpus if the store is bare.
    const scope: Scope =
      artifacts.length > 0 ? { Artifact: artifacts[0].artifact } : "Corpus";
    const query: GraphViewQuery = {
      scope,
      kinds: [],
      include_concept_groups: false,
    };

    const view = await client.graphView(query);
    expect(Array.isArray(view.nodes)).toBe(true);
    expect(Array.isArray(view.edges)).toBe(true);
    // node_total/edge_total are TRUE drained counts; this method never bounds.
    expect(view.node_total).toBe(view.nodes.length);
    expect(view.edge_total).toBe(view.edges.length);
    expect(view.truncated).toBe(false);
    // GraphNode is the SLIM flat projection (FE2A/FE2B): id/name/kind +
    // has_children + enriched at the top level, NO nested `core`/`node`.
    if (view.nodes.length > 0) {
      const n = view.nodes[0];
      expect(typeof n.id).toBe("string");
      expect(typeof n.name).toBe("string");
      expect(typeof n.kind).toBe("string");
      expect(typeof n.has_children).toBe("boolean");
      expect(typeof n.enriched).toBe("boolean");
    }
    // GraphViewEdge is likewise slim: endpoints + relation identity only.
    if (view.edges.length > 0) {
      const e = view.edges[0];
      expect(typeof e.from).toBe("string");
      expect(typeof e.to).toBe("string");
      expect(typeof e.edge_family).toBe("string");
    }
  });

  /**
   * Acceptance (b) — DL-27 F2: trustSet → trustCheck → trustList round-trips
   * against the REAL `/trust_set` `/trust_check` `/trust_list` devserver routes
   * (real bytes). Uses a unique absolute path so a persistent settings.db is not
   * polluted with a fixed fixture across runs.
   */
  it("trust set/check/list round-trips against the live trust routes", async () => {
    const path = `/tmp/hylla-fe-trust-probe-${Date.now()}`;
    await client.trustSet(path, "dir", "trusted");
    // Deepest-ancestor-wins: the exact path resolves to what we just stored.
    expect(await client.trustCheck(path)).toBe("trusted");
    // A path with no covering ancestor is `unknown`, never coerced.
    expect(await client.trustCheck("/no/such/ancestor/anywhere")).toBe(
      "unknown",
    );

    const listing = await client.trustList();
    expect(typeof listing.truncated).toBe("boolean");
    const row = listing.items.find((r) => r.path === path);
    expect(row).toBeDefined();
    expect(row?.kind).toBe("dir");
    expect(row?.decision).toBe("trusted");
    // decided_at is normalized to Unix SECONDS at the client seam.
    expect(typeof row?.decided_at).toBe("number");
    expect(row?.decided_at).toBeGreaterThan(0);

    // Client-side `limit` slicing reports the cut loud (no silent cap).
    if (listing.items.length > 1) {
      const capped = await client.trustList(1);
      expect(capped.items.length).toBe(1);
      expect(capped.truncated).toBe(true);
    }
  });
});

/**
 * Rust widens `EdgeFamily`/`ConfidenceTier`/`EnrichmentStatus`/`Scope` by adding
 * a variant, and every Rust caller then fails to COMPILE. TS sees a bare string
 * (or, for externally-tagged `Scope`, an object KEY), so nothing there can fail
 * — the client seam is the only place a widened token is caught. Both directions
 * are the oracle: every LEGAL token survives, an ILLEGAL one throws naming it.
 */
describe("graph wire-token decode", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    invokeMock.mockReset();
  });

  const client = createHyllaClient({ transport: { kind: "tauri" } });
  const artifactScope = { Artifact: { artifact_id: "hylla", branch: "main" } };
  const window = { version_start: 1, version_end: null };
  const locator = {
    file_path: "src/lib.rs",
    start_byte: 0,
    end_byte: 10,
    start_line: 1,
    start_col: 0,
    end_line: 2,
    end_col: 0,
    region_hash: "0000000000000000",
    file_raw_hash: "0000000000000000",
    file_norm_hash: "0000000000000000",
  };

  const edgeRow = (over: Record<string, unknown> = {}) => ({
    from: "a",
    to: "b",
    edge_family: "depends_on",
    relation_kind: "imports",
    scope: artifactScope,
    algo_provenance: "ts@1.0.0",
    confidence: 1,
    confidence_tier: "EXTRACTED",
    version: window,
    ...over,
  });

  const detail = (over: Record<string, unknown> = {}) => ({
    node: {
      core: {
        id: "a",
        scope: artifactScope,
        kind: "code.Function",
        name: "f",
        locator,
        content: null,
      },
      version: window,
      enrichment: {
        algo_provenance: "summary@1.0.0",
        algo_version: "1",
        review_due: false,
        last_reviewed_at: null,
        review_pass: 1,
        status: "enriched",
        summary: "s",
      },
    },
    incoming: [],
    outgoing: [edgeRow()],
    ...over,
  });

  const view = (edges: unknown[]) => ({
    nodes: [],
    edges,
    node_total: 0,
    edge_total: edges.length,
    truncated: false,
    concept_groups: [],
  });

  const query: GraphViewQuery = {
    scope: "Corpus",
    kinds: [],
    include_concept_groups: false,
  };

  for (const family of ["contains", "depends_on", "defines_value_of"]) {
    it(`graphView round-trips the legal edge_family "${family}"`, async () => {
      invokeMock.mockResolvedValue(
        view([
          edgeRow({
            edge_family: family,
            relation_kind: family === "depends_on" ? "imports" : null,
          }),
        ]),
      );
      const got = await client.graphView(query);
      expect(got.edges[0].edge_family).toBe(family);
    });
  }

  it("graphView throws naming an edge_family neither side declares", async () => {
    invokeMock.mockResolvedValue(view([edgeRow({ edge_family: "calls" })]));
    await expect(client.graphView(query)).rejects.toThrow(HyllaClientError);
    await expect(client.graphView(query)).rejects.toThrow(/"calls"/);
  });

  for (const tier of ["EXTRACTED", "INFERRED", "AMBIGUOUS"]) {
    it(`nodeDetail round-trips the legal confidence_tier "${tier}"`, async () => {
      invokeMock.mockResolvedValue(
        detail({ outgoing: [edgeRow({ confidence_tier: tier })] }),
      );
      const got = await client.nodeDetail("Corpus", "a");
      expect(got.outgoing[0].confidence_tier).toBe(tier);
    });
  }

  it("nodeDetail throws naming a confidence_tier neither side declares", async () => {
    invokeMock.mockResolvedValue(
      detail({ outgoing: [edgeRow({ confidence_tier: "REFUTED" })] }),
    );
    await expect(client.nodeDetail("Corpus", "a")).rejects.toThrow(
      HyllaClientError,
    );
    await expect(client.nodeDetail("Corpus", "a")).rejects.toThrow(/"REFUTED"/);
  });

  for (const status of ["enriched", "enrichment_ineligible"]) {
    it(`nodeDetail round-trips the legal enrichment status "${status}"`, async () => {
      const base = detail();
      invokeMock.mockResolvedValue({
        ...base,
        node: {
          ...base.node,
          enrichment: { ...base.node.enrichment, status },
        },
      });
      const got = await client.nodeDetail("Corpus", "a");
      expect(got.node.enrichment?.status).toBe(status);
    });
  }

  it("nodeDetail throws naming an enrichment status neither side declares", async () => {
    const base = detail();
    invokeMock.mockResolvedValue({
      ...base,
      node: {
        ...base.node,
        enrichment: { ...base.node.enrichment, status: "enrichment_pending" },
      },
    });
    await expect(client.nodeDetail("Corpus", "a")).rejects.toThrow(
      HyllaClientError,
    );
    await expect(client.nodeDetail("Corpus", "a")).rejects.toThrow(
      /"enrichment_pending"/,
    );
  });

  it("nodeDetail keeps a null enrichment null rather than refusing it", async () => {
    invokeMock.mockResolvedValue(
      detail({
        node: { ...detail().node, enrichment: null },
      }),
    );
    const got = await client.nodeDetail("Corpus", "a");
    expect(got.node.enrichment).toBeNull();
  });

  for (const scope of ["Corpus", artifactScope]) {
    it(`nodeDetail round-trips the legal scope ${JSON.stringify(scope)}`, async () => {
      const base = detail();
      invokeMock.mockResolvedValue({
        ...base,
        node: { ...base.node, core: { ...base.node.core, scope } },
      });
      const got = await client.nodeDetail("Corpus", "a");
      expect(got.node.core.scope).toEqual(scope);
    });
  }

  it("nodeDetail throws naming a scope TAG neither side declares", async () => {
    const base = detail();
    invokeMock.mockResolvedValue({
      ...base,
      node: {
        ...base.node,
        core: { ...base.node.core, scope: { Workspace: { id: "w" } } },
      },
    });
    await expect(client.nodeDetail("Corpus", "a")).rejects.toThrow(
      HyllaClientError,
    );
    await expect(client.nodeDetail("Corpus", "a")).rejects.toThrow(/Workspace/);
  });

  it("nodeDetail throws on a scope unit tag neither side declares", async () => {
    const base = detail();
    invokeMock.mockResolvedValue({
      ...base,
      node: { ...base.node, core: { ...base.node.core, scope: "Global" } },
    });
    await expect(client.nodeDetail("Corpus", "a")).rejects.toThrow(/"Global"/);
  });

  it("nodeDetail throws when an edge carries the widened scope tag", async () => {
    invokeMock.mockResolvedValue(
      detail({ outgoing: [edgeRow({ scope: { Workspace: { id: "w" } } })] }),
    );
    await expect(client.nodeDetail("Corpus", "a")).rejects.toThrow(/Workspace/);
  });
});

/**
 * The card-answer seam: the HTTP leg POSTs the snake_case request body the
 * devserver's `POST /card_answer` deserializes, the Tauri leg passes it whole as
 * `hylla_card_answer`'s `request` arg, and a refusal surfaces with the server's
 * status and message. Offline (fetch + invoke stubbed at the transport boundary).
 */
describe("kanbanCardAnswer client seam (offline)", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    vi.restoreAllMocks();
    invokeMock.mockReset();
  });

  const outcome = {
    answer_id: "hylla.work@main/answer/g1",
    run_id: "r1",
    step_key: "draft",
    run_status: "completed",
  };

  it("http arm POSTs /card_answer with card_id, question_id, text and to", async () => {
    let captured: { url: URL; method: string; body: unknown } | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      captured = {
        url: new URL(String(input)),
        method: init?.method ?? "GET",
        body: JSON.parse(String(init?.body)),
      };
      return new Response(JSON.stringify(outcome), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await expect(
      client.kanbanCardAnswer("card-1", "question-1", "ship it", ["asker"]),
    ).resolves.toEqual(outcome);
    expect(captured?.url.pathname).toBe("/card_answer");
    expect(captured?.method).toBe("POST");
    expect(captured?.body).toEqual({
      card_id: "card-1",
      question_id: "question-1",
      text: "ship it",
      to: ["asker"],
    });
  });

  it("http arm surfaces a 409 with the server's message", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async () =>
        new Response(JSON.stringify({ error: "gate answered" }), {
          status: 409,
          headers: { "content-type": "application/json" },
        }),
    );
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    const err = await client
      .kanbanCardAnswer("card-1", "question-1", "again", ["asker"])
      .catch((e: unknown) => e);
    expect(err).toBeInstanceOf(HyllaClientError);
    expect(err).toMatchObject({ kind: "http", status: 409 });
    expect((err as Error).message).toContain("gate answered");
  });

  it("tauri arm invokes hylla_card_answer with the request object", async () => {
    invokeMock.mockResolvedValue(outcome);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await expect(
      client.kanbanCardAnswer("card-1", "question-1", "ship it", ["asker"]),
    ).resolves.toEqual(outcome);
    expect(invokeMock).toHaveBeenCalledWith("hylla_card_answer", {
      request: {
        card_id: "card-1",
        question_id: "question-1",
        text: "ship it",
        to: ["asker"],
      },
    });
  });
});

describe("attachmentRead over the tauri arm (offline)", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => invokeMock.mockReset());

  /** Answers each read with the bytes of `file` from `offset`, `part` at a time. */
  function serve(file: Uint8Array, part: number) {
    invokeMock.mockImplementation(async (_cmd, args) => {
      const { offset } = args as { offset: number };
      return file.slice(offset, offset + part).buffer;
    });
  }

  const file = Uint8Array.from({ length: 10 }, (_, i) => i);

  it("asks for parts in turn until it holds the recorded size, and joins them", async () => {
    // The phone's link carries one frame per answer, so a file larger than
    // one frame arrives as parts.
    serve(file, 4);
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const got = new Uint8Array(await client.attachmentRead("att-1", 10));
    expect([...got]).toEqual([...file]);
    expect(invokeMock.mock.calls).toEqual([
      ["hylla_attachment_read", { attachmentId: "att-1", offset: 0 }],
      ["hylla_attachment_read", { attachmentId: "att-1", offset: 4 }],
      ["hylla_attachment_read", { attachmentId: "att-1", offset: 8 }],
    ]);
  });

  it("takes a whole file in one answer when the desktop sends it whole", async () => {
    serve(file, Number.MAX_SAFE_INTEGER);
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const got = new Uint8Array(await client.attachmentRead("att-1", 10));
    expect(got.byteLength).toBe(10);
    expect(invokeMock).toHaveBeenCalledTimes(1);
  });

  it("asks once for an empty file", async () => {
    serve(new Uint8Array(0), 4);
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const got = await client.attachmentRead("att-1", 0);
    expect(got.byteLength).toBe(0);
    expect(invokeMock).toHaveBeenCalledTimes(1);
  });

  it("fails loud when the parts end short of the recorded size", async () => {
    serve(file, 4);
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await expect(client.attachmentRead("att-1", 12)).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "decode",
    });
  });
});

/**
 * The file-trust seam. The desktop holds a file back with a refusal that
 * carries the file's facts: as an object from the webview's own command and
 * as that object's JSON text over the phone's link. Both must reach the
 * prompt as the same typed facts.
 */
describe("file trust client seam (offline)", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    vi.restoreAllMocks();
    invokeMock.mockReset();
  });

  const trust = {
    attachment_id: "hylla.work@main/attachment/a1",
    state: "unknown",
    file_name: "paper.pdf",
    path: "/Users/dev/papers/paper.pdf",
    size: 2048,
    media_type: "application/pdf",
    sha256: "0".repeat(64),
    attached_by: "research-agent",
    attached_to: "card",
    card_title: "Read the paper",
  };
  const refusal = {
    error: "The file paper.pdf has not been opened before. Hylla asks first.",
    detail: "File: /Users/dev/papers/paper.pdf",
    trust,
  };

  it.each([
    ["the desktop's own object", refusal],
    ["the phone link's JSON text", JSON.stringify(refusal)],
  ])("a held-back read carries the file's facts from %s", async (_from, thrown) => {
    invokeMock.mockRejectedValue(thrown);
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const err = await client.attachmentRead("a1", 2048).catch((e) => e);
    expect(err).toBeInstanceOf(HyllaClientError);
    expect(err.message).toBe(refusal.error);
    expect(attachmentTrustOf(err.body?.trust)).toEqual(trust);
  });

  it("a held-back read over http carries the same facts", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(JSON.stringify(refusal), { status: 403 }),
    );
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });
    const err = await client.attachmentRead("a1", 2048).catch((e) => e);
    expect(err.status).toBe(403);
    expect(attachmentTrustOf(err.body?.trust)).toEqual(trust);
  });

  it("reads no facts off anything that is not exactly them", () => {
    expect(attachmentTrustOf(undefined)).toBeUndefined();
    expect(attachmentTrustOf("trusted")).toBeUndefined();
    expect(attachmentTrustOf({ ...trust, state: "maybe" })).toBeUndefined();
    expect(attachmentTrustOf({ ...trust, path: undefined })).toBeUndefined();
    expect(attachmentTrustOf({ ...trust, size: "2048" })).toBeUndefined();
    const { card_title: _none, ...untitled } = trust;
    expect(attachmentTrustOf(untitled)).toEqual(untitled);
  });

  it("saves an answer by attachment id on both legs", async () => {
    const answered = { ...trust, state: "trusted" };
    invokeMock.mockResolvedValue(answered);
    const tauri = createHyllaClient({ transport: { kind: "tauri" } });
    await expect(tauri.attachmentTrustSet("a1", "trusted")).resolves.toEqual(
      answered,
    );
    expect(invokeMock.mock.calls).toEqual([
      [
        "hylla_attachment_trust_set",
        { attachmentId: "a1", decision: "trusted" },
      ],
    ]);

    let sent: { path: string; body: unknown } | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      sent = {
        path: new URL(String(input)).pathname,
        body: JSON.parse(String(init?.body)),
      };
      return new Response(JSON.stringify({ ...trust, state: "denied" }));
    });
    const http = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });
    await expect(http.attachmentTrustSet("a1", "denied")).resolves.toEqual({
      ...trust,
      state: "denied",
    });
    expect(sent).toEqual({
      path: "/attachment_trust",
      body: { id: "a1", decision: "denied" },
    });
  });

  it("fails loud on an answer or a list that is not the declared shape", async () => {
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    invokeMock.mockResolvedValue(null);
    await expect(
      client.attachmentTrustSet("a1", "trusted"),
    ).rejects.toMatchObject({ kind: "decode" });
    invokeMock.mockResolvedValue([{ path: "/w/a.pdf", decision: "unknown" }]);
    await expect(client.fileTrustList()).rejects.toMatchObject({
      kind: "decode",
    });
    invokeMock.mockResolvedValue("yes");
    await expect(client.fileTrustRevoke("/w/a.pdf")).rejects.toMatchObject({
      kind: "decode",
    });
  });

  it("lists and removes file decisions on both legs", async () => {
    const rows = [
      { path: "/w/a.pdf", decision: "trusted", decided_at: 1_790_000_000 },
    ];
    invokeMock.mockResolvedValueOnce(rows).mockResolvedValueOnce(true);
    const tauri = createHyllaClient({ transport: { kind: "tauri" } });
    await expect(tauri.fileTrustList()).resolves.toEqual(rows);
    await expect(tauri.fileTrustRevoke("/w/a.pdf")).resolves.toBe(true);
    expect(invokeMock.mock.calls).toEqual([
      ["hylla_file_trust_list", undefined],
      ["hylla_file_trust_revoke", { path: "/w/a.pdf" }],
    ]);

    const asked: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input));
      asked.push(`${init?.method ?? "GET"} ${url.pathname}`);
      return new Response(
        JSON.stringify(url.pathname === "/file_trust_list" ? rows : false),
      );
    });
    const http = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });
    await expect(http.fileTrustList()).resolves.toEqual(rows);
    await expect(http.fileTrustRevoke("/w/a.pdf")).resolves.toBe(false);
    expect(asked).toEqual(["GET /file_trust_list", "POST /file_trust_revoke"]);
  });
});

/**
 * The card-delete seam: the HTTP leg POSTs `{card_id, card_version, thread}` to `/card_delete`, the
 * Tauri leg passes it as `hylla_card_delete`'s `request` arg, and a refusal
 * surfaces with the server's status and message.
 */
describe("kanbanCardDelete client seam (offline)", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    vi.restoreAllMocks();
    invokeMock.mockReset();
  });

  const outcome = { card_id: "hylla.work@main/card/k", nodes_closed: 3 };

  it("http arm POSTs /card_delete with the card id", async () => {
    let captured: { url: URL; method: string; body: unknown } | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      captured = {
        url: new URL(String(input)),
        method: init?.method ?? "GET",
        body: JSON.parse(String(init?.body)),
      };
      return new Response(JSON.stringify(outcome), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await expect(
      client.kanbanCardDelete("hylla.work@main/card/k", "v1", [
        "hylla.work@main/comment/c",
      ]),
    ).resolves.toEqual(outcome);
    expect(captured?.url.pathname).toBe("/card_delete");
    expect(captured?.method).toBe("POST");
    expect(captured?.body).toEqual({
      card_id: "hylla.work@main/card/k",
      card_version: "v1",
      thread: ["hylla.work@main/comment/c"],
    });
  });

  it("http arm surfaces a 409 with the server's message", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async () =>
        new Response(JSON.stringify({ error: "still pointed at by child" }), {
          status: 409,
          headers: { "content-type": "application/json" },
        }),
    );
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    const err = await client
      .kanbanCardDelete("hylla.work@main/card/parent", "v1", [])
      .catch((e: unknown) => e);
    expect(err).toBeInstanceOf(HyllaClientError);
    expect(err).toMatchObject({ kind: "http", status: 409 });
    expect((err as Error).message).toContain("still pointed at by child");
  });

  it("tauri arm invokes hylla_card_delete with the request object", async () => {
    invokeMock.mockResolvedValue(outcome);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await expect(
      client.kanbanCardDelete("hylla.work@main/card/k", "v1", []),
    ).resolves.toEqual(outcome);
    expect(invokeMock).toHaveBeenCalledWith("hylla_card_delete", {
      request: {
        card_id: "hylla.work@main/card/k",
        card_version: "v1",
        thread: [],
      },
    });
  });
});

/**
 * Moving and archiving a board card: the HTTP legs POST the request to
 * `/card_move` and `/card_archive`, the Tauri legs pass it as the commands'
 * `request` arg, and a refusal surfaces with the server's status and message.
 */
describe("kanbanCardMove and kanbanCardArchive client seams (offline)", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    vi.restoreAllMocks();
    invokeMock.mockReset();
  });
  const id = "hylla.work@main/card/k";
  const moved = { card_id: id, version: "v2", column: "done", archived: false };
  const archived = { ...moved, column: "todo", archived: true };

  it("http arms POST each request to its route", async () => {
    const asked: { path: string; body: unknown }[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const path = new URL(String(input)).pathname;
      asked.push({ path, body: JSON.parse(String(init?.body)) });
      return new Response(
        JSON.stringify(path === "/card_move" ? moved : archived),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await expect(client.kanbanCardMove(id, "v1", "done")).resolves.toEqual(
      moved,
    );
    await expect(client.kanbanCardArchive(id, "v2")).resolves.toEqual(archived);
    expect(asked).toEqual([
      {
        path: "/card_move",
        body: { card_id: id, card_version: "v1", column: "done" },
      },
      { path: "/card_archive", body: { card_id: id, card_version: "v2" } },
    ]);
  });

  it("http arm surfaces a 409 with the server's message", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(
      async () =>
        new Response(JSON.stringify({ error: "changed since it was read" }), {
          status: 409,
          headers: { "content-type": "application/json" },
        }),
    );
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    const err = await client
      .kanbanCardArchive(id, "v1")
      .catch((e: unknown) => e);
    expect(err).toBeInstanceOf(HyllaClientError);
    expect(err).toMatchObject({ kind: "http", status: 409 });
    expect((err as Error).message).toContain("changed since it was read");
  });

  it("tauri arms invoke the commands with the request object", async () => {
    invokeMock.mockResolvedValueOnce(moved);
    invokeMock.mockResolvedValueOnce(archived);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await expect(client.kanbanCardMove(id, "v1", "done")).resolves.toEqual(
      moved,
    );
    await expect(client.kanbanCardArchive(id, "v2")).resolves.toEqual(archived);
    expect(invokeMock.mock.calls).toEqual([
      [
        "hylla_card_move",
        { request: { card_id: id, card_version: "v1", column: "done" } },
      ],
      ["hylla_card_archive", { request: { card_id: id, card_version: "v2" } }],
    ]);
  });
});

/**
 * A linked file's facts: the HTTP leg GETs `/attachment_trust?id=`, the Tauri
 * leg invokes `hylla_attachment_trust` with the id as `attachmentId`, and an
 * answer that is not the facts is refused rather than trusted.
 */
describe("attachmentTrust client seam (offline)", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    vi.restoreAllMocks();
    invokeMock.mockReset();
  });
  const id = "hylla.work@main/attachment/a";
  const facts = {
    attachment_id: id,
    state: "trusted",
    file_name: "notes.md",
    path: "/work/notes.md",
    size: 7,
    media_type: "text/markdown",
    sha256: "ab",
    attached_by: "orch",
    attached_to: "card",
  };

  it("http arm GETs the facts by id", async () => {
    let asked: URL | undefined;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      asked = new URL(String(input));
      expect(init?.method ?? "GET").toBe("GET");
      return new Response(JSON.stringify(facts), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await expect(client.attachmentTrust(id)).resolves.toEqual(facts);
    expect(asked?.pathname).toBe("/attachment_trust");
    expect(asked?.searchParams.get("id")).toBe(id);
  });

  it("tauri arm invokes hylla_attachment_trust and refuses a malformed answer", async () => {
    invokeMock.mockResolvedValueOnce(facts);
    invokeMock.mockResolvedValueOnce({ state: "trusted" });
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await expect(client.attachmentTrust(id)).resolves.toEqual(facts);
    expect(invokeMock).toHaveBeenCalledWith("hylla_attachment_trust", {
      attachmentId: id,
    });
    await expect(client.attachmentTrust(id)).rejects.toMatchObject({
      kind: "decode",
    });
  });
});

/**
 * The board's change signal and the one-card read: the HTTP legs GET
 * `/kanban_board_mark` and `/kanban_card?id=`, the Tauri legs invoke the
 * commands of the same names with the card id as `cardId`.
 */
describe("kanbanBoardMark and kanbanCard client seams (offline)", () => {
  const invokeMock = vi.mocked(invoke);
  afterEach(() => {
    vi.restoreAllMocks();
    invokeMock.mockReset();
  });
  const id = "hylla.work@main/card/k:1";
  const read = { card: null, free_card: null };

  it("http arms GET the mark and the card by id", async () => {
    const asked: URL[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input));
      asked.push(url);
      const body =
        url.pathname === "/kanban_board_mark" ? { mark: "7:ab" } : read;
      return new Response(JSON.stringify(body), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://127.0.0.1:4952" },
    });

    await expect(client.kanbanBoardMark()).resolves.toEqual({ mark: "7:ab" });
    await expect(client.kanbanCard(id)).resolves.toEqual(read);
    expect(asked.map((u) => u.pathname)).toEqual([
      "/kanban_board_mark",
      "/kanban_card",
    ]);
    expect(asked[1].searchParams.get("id")).toBe(id);
  });

  it("tauri arms invoke the mark and the card commands", async () => {
    invokeMock.mockResolvedValueOnce({ mark: "7:ab" });
    invokeMock.mockResolvedValueOnce(read);
    const client = createHyllaClient({ transport: { kind: "tauri" } });

    await expect(client.kanbanBoardMark()).resolves.toEqual({ mark: "7:ab" });
    await expect(client.kanbanCard(id)).resolves.toEqual(read);
    expect(invokeMock.mock.calls[0][0]).toBe("hylla_kanban_board_mark");
    expect(invokeMock).toHaveBeenCalledWith("hylla_kanban_card", {
      cardId: id,
    });
  });
});
