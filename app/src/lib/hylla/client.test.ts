// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  attachmentTrustOf,
  createHyllaClient,
  GRAPH_VIEW_GIVE_UP_MS,
  GRAPH_VIEW_LIMIT_MS,
  linkReadOf,
  readInParts,
  wireChecks,
} from "./client";
import type { CodeFlowQuery } from "./codeFlow";
import { HyllaClientError } from "./transport";
import {
  type Edge,
  type GraphStep,
  type GraphStepQuery,
  type GraphViewEdge,
  type GraphViewQuery,
  type HarnessProfile,
  type Node as HyllaNode,
  type Scope,
  SEEDED_WORKFLOW_EVENT_NAMES,
  type WorkflowEventPage,
} from "./types";

/**
 * The client's own checks on what a backend answers, run on shapes no real
 * backend sends, so their refusals can be seen. What each backend does send,
 * and the request each arm makes, is proven against the real devserver
 * (`tests/e2e/client-routes.spec.ts`, `board-control-client.spec.ts`) and the
 * real app (`src-tauri/tests/it/real_app_board_control.rs`).
 */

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

/** The error `call` throws, failing the test when it returns. */
function thrown(call: () => unknown): HyllaClientError {
  try {
    call();
  } catch (e) {
    expect(e).toBeInstanceOf(HyllaClientError);
    return e as HyllaClientError;
  }
  throw new Error("the check took what it should refuse");
}

/**
 * The TS wire types serialize BYTE-compatible with serde's external tagging,
 * the invariant this seam rests on. A drift in `Scope`'s shape silently
 * mis-routes every scoped read, so the exact bytes are pinned.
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
 * A trust decision outside the known set is a typed `decode` error, never
 * cast into a bogus union member; a stored row is never "unknown".
 */
describe("trust decision check", () => {
  it.each(["trusted", "denied", "unknown"])("takes %j", (token) => {
    expect(wireChecks.trustDecision(token)).toBe(token);
  });

  it.each(["bogus", null, 1, ""])("refuses %j as a decode error", (token) => {
    expect(thrown(() => wireChecks.trustDecision(token)).kind).toBe("decode");
  });

  it("refuses a stored row that says unknown", () => {
    expect(wireChecks.storableDecision("trusted")).toBe("trusted");
    expect(
      thrown(() => wireChecks.storableDecision("unknown")).message,
    ).toContain("non-storable");
  });
});

/**
 * The seeded event names are byte-equal to the Rust golden, and a name that
 * is not a name is refused; the registry is open, so any other name passes.
 */
describe("workflow event page check", () => {
  const row = (name: unknown) => ({
    id: "01",
    ts_ms: 1,
    scope: "run",
    run_id: "r",
    workflow: "wf",
    step_key: null,
    name,
    payload: {},
    caused_by: null,
  });
  const page = (name: unknown) =>
    ({ items: [row(name)], truncated: true }) as unknown as WorkflowEventPage;

  it("SEEDED_WORKFLOW_EVENT_NAMES equals the Rust golden, in order", () => {
    expect(SEEDED_WORKFLOW_EVENT_NAMES).toEqual(readRustGoldenSeedNames());
  });

  it("passes an unseeded name through, with the page's truncated flag", () => {
    const checked = wireChecks.workflowEventPage(page("my_own_event"));
    expect(checked.items[0].name).toBe("my_own_event");
    expect(checked.truncated).toBe(true);
  });

  it.each([
    null,
    7,
    "",
  ])("refuses an unusable name (%j) as a decode error", (name) => {
    expect(thrown(() => wireChecks.workflowEventPage(page(name))).kind).toBe(
      "decode",
    );
  });
});

/**
 * A list read that arrives as anything but a list is a typed `decode` error
 * naming what was read, never a bare TypeError at the caller's first `.find`.
 */
describe("list check", () => {
  it("takes a list", () => {
    expect(wireChecks.list("model settings", [1])).toEqual([1]);
  });

  it.each([null, {}, "[]"])("refuses %j naming the read", (raw) => {
    const err = thrown(() => wireChecks.list("model settings", raw));
    expect(err.kind).toBe("decode");
    expect(err.message).toContain("model settings came back as");
    expect(err.message).toContain("not a list");
  });
});

/**
 * Rust widens `ApiAuthMode` by adding a variant; TS cannot notice, so the
 * check is the only place a new token is caught. A legal token survives, an
 * illegal one throws naming every accepted token, and a row with no
 * `env_names` list is refused naming the row.
 */
describe("harness profile check", () => {
  const row = (mode: string): HarnessProfile =>
    ({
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
    }) as HarnessProfile;

  it.each(["subscription", "api_key", "none"])("takes %j", (mode) => {
    expect(wireChecks.harnessProfile(row(mode)).api_auth_mode).toBe(mode);
  });

  it("refuses a token neither side declares, naming the ones it takes", () => {
    const err = thrown(() => wireChecks.harnessProfile(row("oauth2")));
    expect(err.message).toMatch(/oauth2/);
    expect(err.message).toMatch(/"none"/);
  });

  it("refuses an unknown output mode", () => {
    expect(
      thrown(() =>
        wireChecks.harnessProfile({
          ...row("none"),
          output_mode: "xml" as HarnessProfile["output_mode"],
        }),
      ).message,
    ).toMatch(/"xml"/);
  });

  it("refuses a row carrying no env_names list, naming the row", () => {
    const { env_names: _dropped, ...bare } = row("none");
    expect(
      thrown(() => wireChecks.harnessProfile(bare as HarnessProfile)).message,
    ).toMatch(/"ollama".*env_names/);
  });
});

/**
 * Rust widens `EdgeFamily`, `ConfidenceTier`, `EnrichmentStatus` and `Scope`
 * by adding a variant, and every Rust caller fails to compile; TS sees a bare
 * string or an object key, so the check is the only place a widened token is
 * caught. Every legal token survives; an illegal one throws naming it.
 */
describe("graph token checks", () => {
  const artifactScope = { Artifact: { artifact_id: "hylla", branch: "main" } };
  const window = { snapshot_start: 1, snapshot_end: null };
  const edge = (over: Record<string, unknown> = {}) =>
    ({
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
    }) as unknown as Edge;
  const node = (over: Record<string, unknown> = {}, enrichment?: unknown) =>
    ({
      core: {
        id: "a",
        scope: artifactScope,
        kind: "code.Function",
        name: "f",
        locator: null,
        content: null,
        ...over,
      },
      version: window,
      enrichment:
        enrichment === undefined
          ? {
              algo_provenance: "summary@1.0.0",
              algo_version: "1",
              review_due: false,
              last_reviewed_at: null,
              review_pass: 1,
              status: "enriched",
              summary: "s",
            }
          : enrichment,
    }) as unknown as HyllaNode;

  it.each([
    "contains",
    "depends_on",
    "defines_value_of",
  ])("takes the edge family %j", (family) => {
    const slim = { from: "a", to: "b", edge_family: family } as GraphViewEdge;
    expect(wireChecks.graphViewEdge(slim).edge_family).toBe(family);
    expect(wireChecks.edge(edge({ edge_family: family })).edge_family).toBe(
      family,
    );
  });

  it("refuses an edge family neither side declares, naming it", () => {
    expect(
      thrown(() => wireChecks.edge(edge({ edge_family: "calls" }))).message,
    ).toMatch(/"calls"/);
  });

  it.each([
    "EXTRACTED",
    "INFERRED",
    "AMBIGUOUS",
  ])("takes the confidence tier %j", (tier) => {
    expect(
      wireChecks.edge(edge({ confidence_tier: tier })).confidence_tier,
    ).toBe(tier);
  });

  it("refuses a confidence tier neither side declares, naming it", () => {
    expect(
      thrown(() => wireChecks.edge(edge({ confidence_tier: "REFUTED" })))
        .message,
    ).toMatch(/"REFUTED"/);
  });

  it.each([
    "enriched",
    "enrichment_ineligible",
  ])("takes the enrichment status %j", (status) => {
    const base = node();
    const checked = wireChecks.node({
      ...base,
      enrichment: {
        ...(base.enrichment as object),
        status,
      } as HyllaNode["enrichment"],
    });
    expect(checked.enrichment?.status).toBe(status);
  });

  it("refuses an enrichment status neither side declares, and keeps null null", () => {
    const base = node();
    expect(
      thrown(() =>
        wireChecks.node({
          ...base,
          enrichment: {
            ...(base.enrichment as object),
            status: "enrichment_pending",
          } as unknown as HyllaNode["enrichment"],
        }),
      ).message,
    ).toMatch(/"enrichment_pending"/);
    expect(wireChecks.node(node({}, null)).enrichment).toBeNull();
  });

  it.each([["Corpus"], [artifactScope]])("takes the scope %j", (scope) => {
    expect(wireChecks.node(node({ scope })).core.scope).toEqual(scope);
    expect(wireChecks.edge(edge({ scope })).scope).toEqual(scope);
  });

  it.each([
    [{ Workspace: { id: "w" } }, /Workspace/],
    ["Global", /"Global"/],
  ])("refuses the scope %j on a node and on an edge", (scope, named) => {
    expect(thrown(() => wireChecks.node(node({ scope }))).message).toMatch(
      named,
    );
    expect(thrown(() => wireChecks.edge(edge({ scope }))).message).toMatch(
      named,
    );
  });
});

/**
 * The file-trust seam: a file's facts are read off an answer or a refusal
 * only when they are exactly the facts; a decision list and a revoke answer
 * are refused unless they are the declared shapes.
 */
describe("file trust checks", () => {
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

  it("reads the facts, and no facts off anything that is not exactly them", () => {
    expect(attachmentTrustOf(trust)).toEqual(trust);
    expect(attachmentTrustOf(undefined)).toBeUndefined();
    expect(attachmentTrustOf(null)).toBeUndefined();
    expect(attachmentTrustOf("trusted")).toBeUndefined();
    expect(attachmentTrustOf({ ...trust, state: "maybe" })).toBeUndefined();
    expect(attachmentTrustOf({ ...trust, path: undefined })).toBeUndefined();
    expect(attachmentTrustOf({ ...trust, size: "2048" })).toBeUndefined();
    const { card_title: _none, ...untitled } = trust;
    expect(attachmentTrustOf(untitled)).toEqual(untitled);
    // A file pinned to a commit names it; a commit that is not words is not.
    const pinned = { ...trust, commit: "a".repeat(40) };
    expect(attachmentTrustOf(pinned)).toEqual(pinned);
    expect(attachmentTrustOf({ ...trust, commit: 7 })).toBeUndefined();
  });

  it("reads each outcome of a linked file's read, and nothing else", () => {
    const attachment = {
      attachment_id: "hylla.work@main/attachment/a1",
      file_name: "attachment.rs",
      size: 2048,
      sha256: "0".repeat(64),
      media_type: "text/x-rust",
      author: "lead",
    };
    const outcomes = [
      {
        outcome: "pinned",
        attachment,
        changed: { state: "edited" },
        lines: 600,
        commit: "a".repeat(40),
        branch: "main",
      },
      {
        outcome: "pinned",
        attachment,
        changed: { state: "not_tracked" },
        lines: 3,
      },
      {
        outcome: "revision_unavailable",
        attachment,
        commit: "a".repeat(40),
        reason: "not_in_repo",
        detail: "object not found",
      },
      { outcome: "content_changed", attachment },
      { outcome: "content_gone", attachment, reason: "No such file" },
      { outcome: "trust_required", trust },
    ];
    for (const o of outcomes) expect(linkReadOf(o)).toEqual(o);
    for (const bad of [
      null,
      { outcome: "pinned", attachment, changed: { state: "maybe" }, lines: 1 },
      { outcome: "pinned", attachment, changed: { state: "edited" } },
      { outcome: "pinned", changed: { state: "edited" }, lines: 1 },
      { outcome: "revision_unavailable", attachment, commit: "a", detail: "" },
      { outcome: "trust_required", trust: { ...trust, state: "maybe" } },
      { outcome: "elsewhere", attachment },
    ]) {
      expect(linkReadOf(bad)).toBeUndefined();
    }
  });

  it("takes a decision list and refuses a row that is not one", () => {
    const rows = [
      { path: "/w/a.pdf", decision: "trusted", decided_at: 1_790_000_000 },
    ];
    expect(wireChecks.fileTrustRows(rows)).toEqual(rows);
    for (const bad of [
      null,
      [{ path: "/w/a.pdf", decision: "unknown", decided_at: 1 }],
      [{ path: "/w/a.pdf", decision: "trusted" }],
    ]) {
      expect(thrown(() => wireChecks.fileTrustRows(bad)).kind).toBe("decode");
    }
  });

  it("takes true or false for a revoke, and nothing else", () => {
    expect(wireChecks.removed("file trust revoke", true)).toBe(true);
    expect(wireChecks.removed("file trust revoke", false)).toBe(false);
    expect(
      thrown(() => wireChecks.removed("file trust revoke", "yes")).message,
    ).toContain('file trust revoke came back as "yes"');
  });
});

/**
 * A file read in parts: parts are asked for in turn until the recorded size
 * is held, then joined; an empty file is one ask; parts that end short of
 * the recorded size are a decode error.
 */
describe("reading a file in parts", () => {
  const file = Uint8Array.from({ length: 10 }, (_, i) => i);
  /** A reader answering `bytes` from each offset, `part` at a time. */
  function reader(bytes: Uint8Array, part: number) {
    const asked: number[] = [];
    const read = async (offset: number) => {
      asked.push(offset);
      return bytes.slice(offset, offset + part).buffer;
    };
    return { asked, read };
  }

  it("asks for parts in turn until it holds the recorded size, and joins them", async () => {
    const { asked, read } = reader(file, 4);
    const got = new Uint8Array(await readInParts("att-1", 10, read));
    expect([...got]).toEqual([...file]);
    expect(asked).toEqual([0, 4, 8]);
  });

  it("takes a whole file in one answer", async () => {
    const { asked, read } = reader(file, Number.MAX_SAFE_INTEGER);
    expect((await readInParts("att-1", 10, read)).byteLength).toBe(10);
    expect(asked).toEqual([0]);
  });

  it("asks once for an empty file", async () => {
    const { asked, read } = reader(new Uint8Array(0), 4);
    expect((await readInParts("att-1", 0, read)).byteLength).toBe(0);
    expect(asked).toEqual([0]);
  });

  it("fails loud when the parts end short of the recorded size", async () => {
    const { read } = reader(file, 4);
    await expect(readInParts("att-1", 12, read)).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "decode",
    });
  });
});

afterEach(() => {
  clearMocks();
  vi.useRealTimers();
});

describe("flowView", () => {
  const query: CodeFlowQuery = {
    scope: { Artifact: { artifact_id: "github.com/me/foo", branch: "main" } },
    request: { focus: "github.com/me/foo@main/f", mode: "calls", hops_up: 2 },
  };
  const answer = {
    focus: "github.com/me/foo@main/f",
    nodes: [],
    edges: [],
    truncation: {
      depth_limited_up: false,
      depth_limited_down: false,
      nodes_cut: 0,
      edges_cut: 0,
      capped_hubs: [],
    },
    missing_focus: true,
  };

  afterEach(() => {
    clearMocks();
    vi.unstubAllGlobals();
  });

  it("asks the desktop's hylla_flow_view with the query under its own key", async () => {
    const calls: { cmd: string; args: unknown }[] = [];
    mockIPC((cmd, args) => {
      calls.push({ cmd, args });
      return answer;
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await expect(client.flowView(query)).resolves.toEqual(answer);
    expect(calls).toEqual([{ cmd: "hylla_flow_view", args: { query } }]);
  });

  it("posts the query as the body of /flow_view over HTTP", async () => {
    const sent: { url: string; method?: string; body?: unknown }[] = [];
    vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => {
      sent.push({
        url: String(input),
        method: init?.method,
        body: JSON.parse(String(init?.body)),
      });
      return Promise.resolve(new Response(JSON.stringify(answer)));
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://flow-view.test" },
    });
    await expect(client.flowView(query)).resolves.toEqual(answer);
    expect(sent).toEqual([
      { url: "http://flow-view.test/flow_view", method: "POST", body: query },
    ]);
  });
});

describe("graphStep", () => {
  const query: GraphStepQuery = {
    scope: { Artifact: { artifact_id: "github.com/me/foo", branch: "main" } },
    request: {
      starts: ["github.com/me/foo@main/f"],
      direction: "up",
      relation: "contains",
    },
  };
  const answer: GraphStep = {
    items: [
      {
        start: "github.com/me/foo@main/f",
        id: "github.com/me/foo@main/file",
        kind: "code.File",
        name: "file",
        family: "contains",
        verb: null,
      },
    ],
    missing_ends: [],
    left_out: 0,
    left_out_verbs: [],
    missing_starts: [],
    limit: 100,
    next_cursor: null,
    truncated: false,
  };

  afterEach(() => {
    clearMocks();
    vi.unstubAllGlobals();
  });

  it("asks the desktop's hylla_graph_step with the query under its own key", async () => {
    const calls: { cmd: string; args: unknown }[] = [];
    mockIPC((cmd, args) => {
      calls.push({ cmd, args });
      return answer;
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await expect(client.graphStep(query)).resolves.toEqual(answer);
    expect(calls).toEqual([{ cmd: "hylla_graph_step", args: { query } }]);
  });

  it("posts the query as the body of /graph_step over HTTP", async () => {
    const sent: { url: string; method?: string; body?: unknown }[] = [];
    vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => {
      sent.push({
        url: String(input),
        method: init?.method,
        body: JSON.parse(String(init?.body)),
      });
      return Promise.resolve(new Response(JSON.stringify(answer)));
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://graph-step.test" },
    });
    await expect(client.graphStep(query)).resolves.toEqual(answer);
    expect(sent).toEqual([
      { url: "http://graph-step.test/graph_step", method: "POST", body: query },
    ]);
  });
});

describe("nodeSource", () => {
  const scope = {
    Artifact: { artifact_id: "github.com/me/foo", branch: "main" },
  };
  const id = "github.com/me/foo@main/f";
  const answer = {
    kind: "found",
    absolute_path: "/work/foo/src/f.rs",
    start_line: 3,
    end_line: 9,
  };

  afterEach(() => {
    clearMocks();
    vi.unstubAllGlobals();
  });

  it("asks the desktop's hylla_node_source with the scope and id under one query", async () => {
    const calls: { cmd: string; args: unknown }[] = [];
    mockIPC((cmd, args) => {
      calls.push({ cmd, args });
      return answer;
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await expect(client.nodeSource(scope, id)).resolves.toEqual(answer);
    expect(calls).toEqual([
      { cmd: "hylla_node_source", args: { query: { scope, id } } },
    ]);
  });

  it("posts the scope and id as the body of /node_source over HTTP", async () => {
    const sent: { url: string; method?: string; body?: unknown }[] = [];
    vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => {
      sent.push({
        url: String(input),
        method: init?.method,
        body: JSON.parse(String(init?.body)),
      });
      return Promise.resolve(new Response(JSON.stringify(answer)));
    });
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://node-source.test" },
    });
    await expect(client.nodeSource(scope, id)).resolves.toEqual(answer);
    expect(sent).toEqual([
      {
        url: "http://node-source.test/node_source",
        method: "POST",
        body: { scope, id },
      },
    ]);
  });
});

describe("graphViewWatched over the desktop's IPC", () => {
  it("ends its answer at the deadline and its settled when the read ends", async () => {
    vi.useFakeTimers();
    let release: (view: unknown) => void = () => {};
    mockIPC(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const call = client.graphViewWatched({
      scope: "Corpus",
      kinds: [],
      include_concept_groups: true,
    });
    let ended = false;
    void call.settled.then(() => {
      ended = true;
    });
    const refused = expect(call.answer).rejects.toMatchObject({
      kind: "tauri",
      timeoutMs: 10_000,
    });
    await vi.advanceTimersByTimeAsync(10_000);
    await refused;
    await vi.advanceTimersByTimeAsync(20_000);
    expect(ended).toBe(false);

    release({ nodes: [], edges: [], node_total: 0, edge_total: 0 });
    await vi.advanceTimersByTimeAsync(0);
    expect(ended).toBe(true);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("gives a read that never ends up at its limit, as a failure", async () => {
    vi.useFakeTimers();
    mockIPC(() => new Promise(() => {}));
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const call = client.graphViewWatched({
      scope: "Corpus",
      kinds: [],
      include_concept_groups: true,
    });
    call.answer.catch(() => {});
    let ended = false;
    void call.settled.then(() => {
      ended = true;
    });
    await vi.advanceTimersByTimeAsync(GRAPH_VIEW_LIMIT_MS);
    expect(ended).toBe(false);
    await vi.advanceTimersByTimeAsync(
      GRAPH_VIEW_GIVE_UP_MS - GRAPH_VIEW_LIMIT_MS - 1,
    );
    expect(ended).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    await expect(call.settled).resolves.toMatchObject({
      ok: false,
      error: {
        kind: "tauri",
        message: "the graph read was given up after 300 s: no answer came",
        timeoutMs: 300_000,
      },
    });
    expect(GRAPH_VIEW_LIMIT_MS).toBe(40_000);
    expect(GRAPH_VIEW_GIVE_UP_MS).toBe(300_000);
  });

  it("parses the view once: the answer and settled hold the same view", async () => {
    mockIPC(() => ({
      nodes: [],
      edges: [{ from: "a", to: "b", edge_family: "contains" }],
      node_total: 0,
      edge_total: 1,
    }));
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const call = client.graphViewWatched({
      scope: "Corpus",
      kinds: [],
      include_concept_groups: true,
    });
    const view = await call.answer;
    const outcome = await call.settled;
    expect(outcome.ok && outcome.view).toBe(view);
  });

  it("ends settled with a typed failure, never a rejection, when the view does not parse", async () => {
    mockIPC(() => ({
      nodes: [],
      edges: [{ from: "a", to: "b", edge_family: "no_such_family" }],
      node_total: 0,
      edge_total: 1,
    }));
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const call = client.graphViewWatched({
      scope: "Corpus",
      kinds: [],
      include_concept_groups: true,
    });
    await expect(call.answer).rejects.toMatchObject({ kind: "decode" });
    await expect(call.settled).resolves.toMatchObject({
      ok: false,
      error: { kind: "decode" },
    });
  });

  it("carries the late view in settled, with its edges parsed as the answer's are", async () => {
    vi.useFakeTimers();
    let release: (view: unknown) => void = () => {};
    mockIPC(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const call = client.graphViewWatched({
      scope: "Corpus",
      kinds: [],
      include_concept_groups: true,
    });
    const refused = expect(call.answer).rejects.toMatchObject({
      timeoutMs: 10_000,
    });
    await vi.advanceTimersByTimeAsync(10_000);
    await refused;

    const wire = { nodes: [], edges: [], node_total: 0, edge_total: 0 };
    release(wire);
    await expect(call.settled).resolves.toEqual({
      ok: true,
      view: { ...wire, edges: [] },
    });
  });

  it("carries a late refusal in settled", async () => {
    vi.useFakeTimers();
    let fail: (why: unknown) => void = () => {};
    mockIPC(
      () =>
        new Promise((_resolve, reject) => {
          fail = reject;
        }),
    );
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const call = client.graphViewWatched({
      scope: "Corpus",
      kinds: [],
      include_concept_groups: true,
    });
    const refused = expect(call.answer).rejects.toMatchObject({
      timeoutMs: 10_000,
    });
    await vi.advanceTimersByTimeAsync(10_000);
    await refused;

    fail("the desktop refused");
    await expect(call.settled).resolves.toMatchObject({
      ok: false,
      error: { kind: "tauri", message: "the desktop refused" },
    });
  });
});

describe("graphViewWatched over HTTP", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("ends the read with its deadline: the request is aborted, and settled holds the failure", async () => {
    vi.useFakeTimers();
    let aborted = false;
    vi.stubGlobal(
      "fetch",
      (_input: RequestInfo | URL, init?: RequestInit) =>
        new Promise((_resolve, reject) => {
          init?.signal?.addEventListener("abort", () => {
            aborted = true;
            reject(new DOMException("Aborted", "AbortError"));
          });
        }),
    );
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: "http://graph-view.test" },
    });
    const call = client.graphViewWatched({
      scope: "Corpus",
      kinds: [],
      include_concept_groups: true,
    });
    const refused = expect(call.answer).rejects.toMatchObject({
      kind: "network",
      timeoutMs: 10_000,
    });
    await vi.advanceTimersByTimeAsync(10_000);
    await refused;
    expect(aborted).toBe(true);
    await expect(call.settled).resolves.toMatchObject({
      ok: false,
      error: { kind: "network", timeoutMs: 10_000 },
    });
  });
});
