// @vitest-environment jsdom

import { createServer, type IncomingMessage, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { RemoteError } from "@/lib/remote/rpcClient";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createHyllaClient } from "./client";
import {
  HTTP_BODY_TIMEOUT_MS,
  HTTP_TIMEOUT_MS,
  HyllaClientError,
  httpBytes,
  httpRequest,
  isTauriRuntime,
  LINK_DOWN,
  tauriInvoke,
  tauriInvokeRaw,
} from "./transport";

/**
 * The transport primitives under conditions no Hylla backend produces on
 * demand: a hung or dropped IPC reply, a torn or malformed HTTP body.
 *
 * The IPC side goes through Tauri's documented boundary mock (`mockIPC`), the
 * one stand-in for front-end tests; the HTTP side through a
 * plain server on a real socket, so the real `fetch` reads real bytes. What
 * each Hylla route and command answers is proven against the real devserver
 * (`tests/e2e/client-routes.spec.ts`) and the real app
 * (`src-tauri/tests/real_app_board_control.rs`).
 */

afterEach(() => {
  const internals = (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
  if (typeof internals === "object" && internals !== null) clearMocks();
  vi.useRealTimers();
  delete (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
});

/** A server on a free local port answering each request with `answer`. */
async function serve(
  answer: (
    req: IncomingMessage,
    body: string,
    res: import("node:http").ServerResponse,
  ) => void,
): Promise<{ base: string; server: Server }> {
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (c) => {
      body += c;
    });
    req.on("end", () => answer(req, body, res));
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  return { base: `http://127.0.0.1:${port}`, server };
}

function close(server: Server): Promise<void> {
  server.closeAllConnections();
  return new Promise((resolve) => server.close(() => resolve()));
}

/**
 * The leg the whole front end hangs off is decided by a CALLABLE `invoke`,
 * never by the global's name: a page holding a bare object under the name
 * once rejected every call with no HTTP request made, a live backend two
 * lines of JSON away.
 */
describe("isTauriRuntime leg selection", () => {
  const KEY = "__TAURI_INTERNALS__";
  const set = (value: unknown) => {
    (globalThis as Record<string, unknown>)[KEY] = value;
  };

  it("with no injected global, there is no IPC leg", () => {
    expect(isTauriRuntime()).toBe(false);
  });

  it.each([
    ["a bare object", {}],
    ["metadata but no invoke", { metadata: { currentWindow: { label: "x" } } }],
    ["a non-callable invoke", { invoke: "not-a-function" }],
    ["null", null],
  ])("a global carrying %s is no IPC leg", (_shape, value) => {
    set(value);
    expect(isTauriRuntime()).toBe(false);
  });

  it("once the shell provides a callable invoke, the client drives it", async () => {
    const asked: string[] = [];
    mockIPC((cmd) => {
      asked.push(cmd);
      return [];
    });
    set((window as unknown as Record<string, unknown>)[KEY]);
    expect(isTauriRuntime()).toBe(true);
    await createHyllaClient().listArtifacts();
    expect(asked).toEqual(["hylla_list_artifacts"]);
  });

  it("an explicit transport overrides detection", async () => {
    const asked: string[] = [];
    mockIPC((cmd) => {
      asked.push(cmd);
      return [];
    });
    set((window as unknown as Record<string, unknown>)[KEY]);
    const { base, server } = await serve((_req, _body, res) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end("[]");
    });
    try {
      const pinned = createHyllaClient({
        transport: { kind: "http", baseUrl: base },
      });
      await expect(pinned.listArtifacts()).resolves.toEqual([]);
      expect(asked).toEqual([]);
    } finally {
      await close(server);
    }
  });
});

/**
 * An ingest answers only when it is done, so over IPC it waits the declared
 * `ingest.wait`, never the read deadline. The HTTP leg is proven against the
 * real devserver (`tests/e2e/ingest-wait.spec.ts`).
 */
describe("ingestStart over IPC waits the declared time", () => {
  const REQUEST = {
    repo: "/work/r",
    artifact: { artifact_id: "r", branch: "main" },
    version: "0.0.0",
    artifact_type: "code",
    prompt_profile: "default",
    ignore: [],
  };

  it("lands past the read deadline, and gives up at the declared wait", async () => {
    vi.useFakeTimers();
    let hang = false;
    mockIPC(
      () =>
        new Promise((resolve) => {
          if (!hang)
            setTimeout(
              () => resolve({ nodes_written: 7 }),
              HTTP_TIMEOUT_MS * 3,
            );
        }),
    );
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const landed = client.ingestStart(REQUEST as never, HTTP_TIMEOUT_MS * 6);
    await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS * 3);
    await expect(landed).resolves.toEqual({ nodes_written: 7 });

    hang = true;
    const stuck = client.ingestStart(REQUEST as never, 2_000);
    const assertion = expect(stuck).rejects.toMatchObject({
      kind: "tauri",
      timeoutMs: 2_000,
    });
    await vi.advanceTimersByTimeAsync(2_000);
    await assertion;
  });
});

/**
 * The card graph read crosses as the core gives it: over IPC the command and
 * its `cardId`, over HTTP the route and its `id`, and `null` for an id no
 * card holds.
 */
describe("kanbanCardGraph on each leg", () => {
  const GRAPH = {
    cards: [
      {
        id: "c-focus",
        key: "focus",
        title: "Focus",
        column: "todo",
        archived: false,
      },
      {
        id: "c-blocker",
        key: "blocker",
        title: null,
        column: null,
        archived: true,
      },
    ],
    edges: [{ from: "c-focus", to: "c-blocker", kind: "wait" }],
    waits_on_focus: "not_read",
    left_out: {
      cards: 0,
      not_shown: 1,
      ties_unread: false,
      links_elsewhere: 0,
      waits_elsewhere: 0,
      waits_out_of_sight: 0,
      duties_unreadable: 0,
      archived: 0,
      ties: 0,
    },
  };

  it("over IPC, asks the graph command for the card and answers its graph", async () => {
    const asked: [string, unknown][] = [];
    mockIPC((cmd, args) => {
      asked.push([cmd, args]);
      return (args as { cardId?: string }).cardId === "c-focus" ? GRAPH : null;
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await expect(client.kanbanCardGraph("c-focus")).resolves.toEqual(GRAPH);
    await expect(client.kanbanCardGraph("c-none")).resolves.toBeNull();
    expect(asked).toEqual([
      ["hylla_kanban_card_graph", { cardId: "c-focus" }],
      ["hylla_kanban_card_graph", { cardId: "c-none" }],
    ]);
  });

  it("over HTTP, asks the graph route for the card and answers its graph", async () => {
    const seen: { method?: string; url?: string }[] = [];
    const { base, server } = await serve((req, _body, res) => {
      seen.push({ method: req.method, url: req.url });
      const id = new URL(req.url ?? "", "http://x").searchParams.get("id");
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify(id === "c-focus" ? GRAPH : null));
    });
    try {
      const client = createHyllaClient({
        transport: { kind: "http", baseUrl: base },
      });
      await expect(client.kanbanCardGraph("c-focus")).resolves.toEqual(GRAPH);
      await expect(client.kanbanCardGraph("c-none")).resolves.toBeNull();
      expect(
        seen.map(({ method, url }) => {
          const at = new URL(url ?? "", base);
          return [method, at.pathname, at.searchParams.get("id")];
        }),
      ).toEqual([
        ["GET", "/kanban_card_graph", "c-focus"],
        ["GET", "/kanban_card_graph", "c-none"],
      ]);
    } finally {
      await close(server);
    }
  });
});

/**
 * The board graph read crosses as the core gives it: over IPC the command and
 * its `includeArchived`, over HTTP the route and its `include_archived`.
 */
describe("kanbanBoardGraph on each leg", () => {
  const graph = (archived: boolean) => ({
    cards: [
      { id: "c-a", key: "a", title: "A", column: "todo", archived: false },
      ...(archived
        ? [
            {
              id: "c-old",
              key: "old",
              title: null,
              column: null,
              archived: true,
            },
          ]
        : []),
    ],
    edges: archived ? [{ from: "c-a", to: "c-old", kind: "link" }] : [],
    left_out: {
      cards: 0,
      not_shown: 0,
      ties_unread: false,
      links_elsewhere: 0,
      waits_elsewhere: 0,
      waits_out_of_sight: 0,
      duties_unreadable: 0,
      archived: archived ? 0 : 1,
      ties: archived ? 0 : 1,
    },
  });

  it("over IPC, asks the board graph command with the archived choice", async () => {
    const asked: [string, unknown][] = [];
    mockIPC((cmd, args) => {
      asked.push([cmd, args]);
      return graph((args as { includeArchived: boolean }).includeArchived);
    });
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    await expect(client.kanbanBoardGraph(false)).resolves.toEqual(graph(false));
    await expect(client.kanbanBoardGraph(true)).resolves.toEqual(graph(true));
    expect(asked).toEqual([
      ["hylla_kanban_board_graph", { includeArchived: false }],
      ["hylla_kanban_board_graph", { includeArchived: true }],
    ]);
  });

  it("over HTTP, asks the board graph route with the archived choice", async () => {
    const seen: { method?: string; url?: string }[] = [];
    const { base, server } = await serve((req, _body, res) => {
      seen.push({ method: req.method, url: req.url });
      const asked = new URL(req.url ?? "", "http://x").searchParams.get(
        "include_archived",
      );
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify(graph(asked === "true")));
    });
    try {
      const client = createHyllaClient({
        transport: { kind: "http", baseUrl: base },
      });
      await expect(client.kanbanBoardGraph(false)).resolves.toEqual(
        graph(false),
      );
      await expect(client.kanbanBoardGraph(true)).resolves.toEqual(graph(true));
      expect(
        seen.map(({ method, url }) => {
          const at = new URL(url ?? "", base);
          return [method, at.pathname, at.searchParams.get("include_archived")];
        }),
      ).toEqual([
        ["GET", "/kanban_board_graph", "false"],
        ["GET", "/kanban_board_graph", "true"],
      ]);
    } finally {
      await close(server);
    }
  });
});

/**
 * The HTTP primitive on a real socket: method inference, an empty body as
 * success, a torn body as a network error, a syntax error as a decode error,
 * and every non-2xx as a typed http error carrying its status and body.
 */
describe("httpRequest transport primitive", () => {
  it("DELETE with a query and no body returns null on 204", async () => {
    let seen: { method?: string; url?: string; type?: string } = {};
    const { base, server } = await serve((req, _body, res) => {
      seen = {
        method: req.method,
        url: req.url,
        type: req.headers["content-type"],
      };
      res.writeHead(204).end();
    });
    try {
      const out = await httpRequest<null>(base, "/harness", {
        method: "DELETE",
        query: { name: "codex" },
      });
      expect(out).toBeNull();
      expect(seen.method).toBe("DELETE");
      expect(new URL(seen.url ?? "", base).searchParams.get("name")).toBe(
        "codex",
      );
      expect(seen.type).toBeUndefined();
    } finally {
      await close(server);
    }
  });

  it("a body infers POST JSON and an empty answer is null", async () => {
    let seen: { method?: string; type?: string; body?: string } = {};
    const { base, server } = await serve((req, body, res) => {
      seen = { method: req.method, type: req.headers["content-type"], body };
      res.writeHead(204).end();
    });
    try {
      expect(
        await httpRequest<null>(base, "/harness", { body: { name: "codex" } }),
      ).toBeNull();
      expect(seen).toEqual({
        method: "POST",
        type: "application/json",
        body: '{"name":"codex"}',
      });
    } finally {
      await close(server);
    }
  });

  it("a torn body read is a NETWORK error, never a decode 'malformed JSON'", async () => {
    const { base, server } = await serve((_req, _body, res) => {
      res.writeHead(200, {
        "content-type": "application/json",
        "content-length": "100",
      });
      res.flushHeaders();
      // The headers and part of the body arrive; then the stream breaks.
      res.write('{"partial":', () => {
        setTimeout(() => res.socket?.destroy(), 50);
      });
    });
    try {
      const err = await httpRequest<unknown>(base, "/graph_head").catch(
        (e: unknown) => e,
      );
      expect(err).toBeInstanceOf(HyllaClientError);
      expect((err as HyllaClientError).kind).toBe("network");
      expect((err as HyllaClientError).message).toContain("body read");
      expect((err as HyllaClientError).message).not.toContain("malformed JSON");
      // The core was reached: its answer had begun.
      expect((err as HyllaClientError).responded).toBe(true);
      // The body budget is a SEPARATE, more generous deadline than the connect one.
      expect(HTTP_BODY_TIMEOUT_MS).toBeGreaterThan(HTTP_TIMEOUT_MS);
    } finally {
      await close(server);
    }
  });

  it("a body read past its budget is a network error from a core that answered", async () => {
    vi.useFakeTimers();
    // The headers come; the body never ends until the read is aborted.
    vi.stubGlobal(
      "fetch",
      async (_input: RequestInfo | URL, init?: RequestInit) =>
        new Response(
          new ReadableStream({
            start(controller) {
              init?.signal?.addEventListener("abort", () =>
                controller.error(new DOMException("Aborted", "AbortError")),
              );
            },
          }),
          { status: 200 },
        ),
    );
    try {
      const p = httpRequest("http://core.test", "/graph_view", { body: {} });
      const assertion = expect(p).rejects.toMatchObject({
        kind: "network",
        responded: true,
        message: `body read from /graph_view timed out after ${HTTP_BODY_TIMEOUT_MS}ms`,
      });
      await vi.advanceTimersByTimeAsync(HTTP_BODY_TIMEOUT_MS);
      await assertion;
    } finally {
      vi.unstubAllGlobals();
      vi.useRealTimers();
    }
  });

  it("a refused connection is a network error from a core that never answered", async () => {
    const { base, server } = await serve(() => {});
    await close(server);
    const err = await httpRequest<unknown>(base, "/graph_head").catch(
      (e: unknown) => e,
    );
    expect(err).toMatchObject({ kind: "network", timeoutMs: undefined });
    expect((err as HyllaClientError).responded).toBeUndefined();
  });

  it("a whole body that is not JSON is a decode error", async () => {
    const { base, server } = await serve((_req, _body, res) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end("{ not: json");
    });
    try {
      const err = await httpRequest<unknown>(base, "/graph_head").catch(
        (e: unknown) => e,
      );
      expect((err as HyllaClientError).kind).toBe("decode");
      expect((err as HyllaClientError).message).toContain("malformed JSON");
    } finally {
      await close(server);
    }
  });

  it("a non-2xx is a typed http error; a JSON error body is typed data, prose is not", async () => {
    const body = { error: "refused", unparseable: { formats: [] } };
    const { base, server } = await serve((req, _body, res) => {
      if (req.url?.startsWith("/json")) {
        res.writeHead(400, { "content-type": "application/json" });
        res.end(JSON.stringify(body));
      } else {
        res.writeHead(404).end("no such name");
      }
    });
    try {
      await expect(
        httpRequest<unknown>(base, "/json", { body: {} }),
      ).rejects.toMatchObject({ kind: "http", status: 400, body });
      // The answer's own words travel apart from the request line.
      await expect(
        httpRequest<null>(base, "/prose", { method: "DELETE" }),
      ).rejects.toMatchObject({
        kind: "http",
        status: 404,
        body: undefined,
        detail: "no such name",
        message: "404 /prose: no such name",
      });
    } finally {
      await close(server);
    }
  });

  it("a connect deadline that trips is a network error naming it, for JSON and for bytes", async () => {
    vi.useFakeTimers();
    const { base, server } = await serve(() => {
      // Never answers.
    });
    try {
      const bytes = httpBytes(base, "/attachment", { id: "a" });
      const bytesAssertion = expect(bytes).rejects.toMatchObject({
        kind: "network",
        timeoutMs: HTTP_TIMEOUT_MS,
      });
      await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
      await bytesAssertion;
      const p = httpRequest(base, "/graph_head");
      const assertion = expect(p).rejects.toMatchObject({
        kind: "network",
        timeoutMs: HTTP_TIMEOUT_MS,
      });
      await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
      await assertion;
    } finally {
      vi.useRealTimers();
      await close(server);
    }
  });
});

/**
 * The `invoke` leg's hard deadline: a hung command rejects as a
 * typed `tauri` error rather than pending forever and latching a poller.
 */
describe("tauriInvoke deadline and refusals", () => {
  it("rejects with a typed tauri timeout when invoke never settles", async () => {
    vi.useFakeTimers();
    mockIPC(() => new Promise<never>(() => {}));
    const p = tauriInvoke("hylla_workflow_events", undefined, 5_000);
    const assertion = expect(p).rejects.toMatchObject({
      name: "HyllaClientError",
      kind: "tauri",
      message: expect.stringContaining("timed out after 5000ms"),
    });
    await vi.advanceTimersByTimeAsync(5_000);
    await assertion;
  });

  it("resolves the answer when it settles before the deadline", async () => {
    mockIPC(() => ({ items: [], truncated: false }));
    await expect(
      tauriInvoke<{ items: unknown[]; truncated: boolean }>(
        "hylla_workflow_events",
      ),
    ).resolves.toEqual({ items: [], truncated: false });
    expect(HTTP_TIMEOUT_MS).toBe(10_000);
  });

  it("wraps a plain-string rejection as a typed tauri error", async () => {
    mockIPC(() => {
      throw "FeError: no such workflow";
    });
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
    for (const drop of [
      new RemoteNotConnected("hylla_kanban_board_mark"),
      new RemoteError("disconnected", "link to the desktop failed"),
    ]) {
      mockIPC(() => {
        throw drop;
      });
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
    mockIPC(() => {
      throw new Error("an internal failure");
    });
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
      mockIPC(() => {
        throw rejection;
      });
      await expect(tauriInvoke("hylla_ingest_start")).rejects.toMatchObject({
        kind: "tauri",
        message: body.error,
        body,
      });
    }
  });
});
