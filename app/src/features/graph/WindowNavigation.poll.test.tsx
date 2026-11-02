// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import type {
  GraphHead,
  GraphView,
  GraphWindowQuery,
  Scope,
} from "@/lib/hylla";
import { HTTP_TIMEOUT_MS } from "@/lib/hylla/transport";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { WindowNavigation } from "./WindowNavigation";
import { useGraphStore } from "./store";
import { POLL_INTERVAL_MS, useGraphData } from "./useGraphData";

const ARTIFACT = { artifact_id: "navigation-poll", branch: "main" };
const SCOPE: Scope = { Artifact: ARTIFACT };
const HEAD: GraphHead = { node_count: 4, edge_count: 4, max_snapshot: 3 };
const ID = "navigation-poll@main/target";
const EXCLUDED = {
  nodes: 0,
  nodes_by_kind: {},
  edges_dangling_filtered: 0,
  edges_dangling_unresolved: 0,
};
const COUNTS = {
  raw_nodes: 4,
  included_nodes: 4,
  excluded_by_kind: {},
  drawn_edges: 4,
  crossing_edges: 0,
  filtered_edges: 0,
  unresolved_edges: 0,
};

type Action = "Next nodes" | "Go to ID" | "Next edge page";
const ACTIONS: Action[] = ["Next nodes", "Go to ID", "Next edge page"];

function query(
  position: GraphWindowQuery["position"],
  edgeAfter: string | null = null,
): GraphWindowQuery {
  return {
    scope: SCOPE,
    kinds: [],
    position,
    edge_after: edgeAfter,
    edge_class: "drawn",
  };
}

function target(action: Action): GraphWindowQuery {
  if (action === "Next nodes") return query({ next: "next:A-to-B" });
  if (action === "Go to ID") return query({ at_id: ID });
  return query({ window: "window:A" }, "edges:A:page-2");
}

function view(page: "A" | "B", action: Action): GraphView {
  const ids =
    page === "B" && action !== "Next edge page"
      ? [ID, "navigation-poll@main/target-child"]
      : ["navigation-poll@main/source", "navigation-poll@main/source-child"];
  return {
    nodes: ids.map((id, index) => ({
      id,
      name: `${page}-${index}`,
      kind: "code.function_item",
      has_children: false,
      enriched: false,
    })),
    edges: [
      {
        from: ids[0],
        to: ids[1],
        edge_family: "depends_on",
        relation_kind: page === "A" ? "calls" : "references",
      },
    ],
    node_total: 2,
    edge_total: 1,
    truncated: false,
    concept_groups: [],
    excluded: EXCLUDED,
    navigation: {
      counts: COUNTS,
      window:
        page === "B" && action !== "Next edge page" ? "window:B" : "window:A",
      next: page === "A" ? "next:A-to-B" : null,
      edge_next: page === "A" ? "edges:A:page-2" : null,
      edge_class: "drawn",
      window_size: { nodes: 2 },
    },
  };
}

// Wire tuples are built separately from the decoded store expectation.
function reply(page: "A" | "B", action: Action) {
  const isTarget = page === "B" && action !== "Next edge page";
  return {
    graph: {
      ids: isTarget
        ? [ID, "navigation-poll@main/target-child"]
        : ["navigation-poll@main/source", "navigation-poll@main/source-child"],
      relations: [["depends_on", page === "A" ? "calls" : "references"]],
      nodes: [
        [0, `${page}-0`, "code.function_item", false, false],
        [1, `${page}-1`, "code.function_item", false, false],
      ],
      edges: [[0, 1, 0]],
      node_total: 2,
      edge_total: 1,
      truncated: false,
      concept_groups: [],
      excluded: EXCLUDED,
    },
    navigation: {
      counts: COUNTS,
      window: isTarget ? "window:B" : "window:A",
      next: page === "A" ? "next:A-to-B" : null,
      edge_next: page === "A" ? "edges:A:page-2" : null,
      edge_class: "drawn",
      window_size: { nodes: 2 },
    },
  };
}

function peer(action: Action) {
  const pending = new Set<() => void>();
  let settled = 0;
  let headsSettled = 0;
  const unexpected: unknown[] = [];
  const d = desktop({
    hylla_list_artifacts: () => [{ artifact: ARTIFACT, meta: {} }],
    hylla_graph_head: (args) => {
      expect(args).toEqual({ scope: SCOPE });
      headsSettled += 1;
      return HEAD;
    },
    hylla_graph_reads_settings: () => ({
      registration_lease_ms: 30000,
      registration_max_inflight: 2,
    }),
    hylla_graph_view_register: ({ requestId }) => {
      expect(requestId).toEqual(expect.any(String));
      expect(requestId).not.toBe("");
      return null;
    },
    hylla_graph_view_cancel: () => null,
    hylla_graph_window: async ({ requestId, query: raw }) => {
      expect(d.calls("hylla_graph_view_register")).toContainEqual({
        requestId,
      });
      const requested = raw as GraphWindowQuery;
      let page: "A" | "B" = "A";
      if (JSON.stringify(requested) === JSON.stringify(target(action))) {
        page = "B";
        await new Promise<void>((resolve) => {
          const release = () => {
            pending.delete(release);
            resolve();
          };
          pending.add(release);
        });
      } else if (JSON.stringify(requested) !== JSON.stringify(query("first"))) {
        // Recovery of the displayed A is observable, but must not block B's release.
        unexpected.push(requested);
      }
      settled += 1;
      return reply(page, action);
    },
  });
  return {
    ...d,
    unexpected,
    release() {
      for (const release of [...pending]) release();
    },
    get pending() {
      return pending.size;
    },
    get settled() {
      return settled;
    },
    get headsSettled() {
      return headsSettled;
    },
  };
}

let native: ReturnType<typeof peer> | undefined;
let savedStore: ReturnType<typeof useGraphStore.getState>;
let savedUrl: string;
let savedHistory: unknown;
let savedTauri: PropertyDescriptor | undefined;

async function advance(ms = 0) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

beforeEach(() => {
  savedStore = useGraphStore.getState();
  savedUrl = window.location.href;
  savedHistory = window.history.state;
  savedTauri = Object.getOwnPropertyDescriptor(window, "__TAURI_INTERNALS__");
  useGraphStore.setState(useGraphStore.getInitialState(), true);
  window.history.replaceState(
    null,
    "",
    `/?artifact_id=${ARTIFACT.artifact_id}&branch=main`,
  );
  vi.useFakeTimers();
  vi.setSystemTime(0);
});

afterEach(async () => {
  try {
    cleanup();
    await act(async () => {
      native?.release();
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(native?.pending).toBe(0);
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    clearMocks();
    if (savedTauri)
      Object.defineProperty(window, "__TAURI_INTERNALS__", savedTauri);
    else Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    vi.useRealTimers();
    window.history.replaceState(savedHistory, "", savedUrl);
    useGraphStore.setState(savedStore, true);
    native = undefined;
  }
});

describe("WindowNavigation pending intent versus healthy polling", () => {
  it.each(
    ACTIONS,
  )("publishes the same held B from %s after its display timeout and a healthy poll", async (action) => {
    const d = peer(action);
    native = d;
    function GraphWindow() {
      useGraphData(d.client);
      return <WindowNavigation />;
    }
    const mounted = render(<GraphWindow />);
    await advance();
    expect(useGraphStore.getState().view).toEqual(view("A", action));
    expect(useGraphStore.getState().status).toBe("ready");
    expect(d.calls("hylla_graph_window").map((call) => call.query)).toEqual([
      query("first"),
    ]);
    expect(d.headsSettled).toBe(1);

    // Keep the display deadline separate from the poll timer's boundary.
    await advance(1);
    if (action === "Go to ID") {
      fireEvent.change(screen.getByLabelText("Exact node ID"), {
        target: { value: ID },
      });
    }
    fireEvent.click(screen.getByRole("button", { name: action, exact: true }));
    await advance();
    const ids = d
      .calls("hylla_graph_view_register")
      .map((call) => call.requestId);
    expect(ids).toHaveLength(2);
    expect(new Set(ids).size).toBe(2);
    expect(d.calls("hylla_graph_window").map((call) => call.requestId)).toEqual(
      ids,
    );
    expect(d.calls("hylla_graph_window").map((call) => call.query)).toEqual([
      query("first"),
      target(action),
    ]);
    expect(d.pending).toBe(1);
    expect(d.settled).toBe(1);
    expect(useGraphStore.getState().status).toBe("loading");

    await advance(HTTP_TIMEOUT_MS + 1);
    const headsAtTimeout =
      1 + Math.floor((HTTP_TIMEOUT_MS + 2) / POLL_INTERVAL_MS);
    expect(d.calls("hylla_graph_head")).toEqual(
      Array.from({ length: headsAtTimeout }, () => ({ scope: SCOPE })),
    );
    expect(d.headsSettled).toBe(headsAtTimeout);
    expect(useGraphStore.getState().status).toBe("error");
    expect(useGraphStore.getState().error).toBe(
      `invoke hylla_graph_window timed out after ${HTTP_TIMEOUT_MS}ms`,
    );
    expect(useGraphStore.getState().view).toEqual(view("A", action));
    expect(d.pending).toBe(1);
    expect(d.settled).toBe(1);
    expect(d.calls("hylla_graph_view_cancel")).toEqual([]);

    await advance(POLL_INTERVAL_MS);
    const headsBeforeRelease = headsAtTimeout + 1;
    expect(d.calls("hylla_graph_head")).toEqual(
      Array.from({ length: headsBeforeRelease }, () => ({ scope: SCOPE })),
    );
    expect(d.headsSettled).toBe(headsBeforeRelease);
    expect(d.pending).toBe(1);
    // A failed recovery assertion must not hide the original completion's liveness.
    expect
      .soft(d.calls("hylla_graph_window").map((call) => call.query))
      .toEqual([query("first"), target(action)]);
    expect
      .soft(d.calls("hylla_graph_view_register"))
      .toEqual(ids.map((requestId) => ({ requestId })));
    expect.soft(d.unexpected).toEqual([]);
    expect.soft(d.settled).toBe(1);
    expect.soft(d.calls("hylla_graph_view_cancel")).toEqual([]);

    await act(async () => {
      d.release();
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(d.pending).toBe(0);
    expect.soft(useGraphStore.getState().view).toEqual(view("B", action));
    expect.soft(useGraphStore.getState().status).toBe("ready");
    expect.soft(useGraphStore.getState().error).toBeNull();
    expect.soft(useGraphStore.getState().revisionInvalid).toBe(false);
    expect.soft(useGraphStore.getState().scope).toEqual(SCOPE);
    expect.soft(useGraphStore.getState().head).toEqual(HEAD);

    for (let tick = 1; tick <= 2; tick += 1) {
      await advance(POLL_INTERVAL_MS);
      expect(d.calls("hylla_graph_head")).toHaveLength(
        headsBeforeRelease + tick,
      );
      expect(d.headsSettled).toBe(headsBeforeRelease + tick);
      expect.soft(useGraphStore.getState().view).toEqual(view("B", action));
      expect.soft(useGraphStore.getState().status).toBe("ready");
    }
    expect
      .soft(d.calls("hylla_graph_window").map((call) => call.query))
      .toEqual([query("first"), target(action)]);
    expect
      .soft(d.calls("hylla_graph_window").map((call) => call.requestId))
      .toEqual(ids);
    expect
      .soft(d.calls("hylla_graph_view_register"))
      .toEqual(ids.map((requestId) => ({ requestId })));
    expect.soft(d.calls("hylla_graph_reads_settings")).toHaveLength(2);
    expect.soft(d.unexpected).toEqual([]);
    expect.soft(d.settled).toBe(2);
    expect.soft(d.calls("hylla_graph_view_cancel")).toEqual([]);
    mounted.unmount();
    await advance();
    expect.soft(d.calls("hylla_graph_view_cancel")).toEqual([]);
    expect(vi.getTimerCount()).toBe(0);
    await advance(POLL_INTERVAL_MS);
    expect(d.calls("hylla_graph_head")).toHaveLength(headsBeforeRelease + 2);
  });

  for (const withPoll of [false, true]) {
    describe(
      withPoll
        ? "healthy-poll-before-release"
        : "no-poll-before-release control",
      () => {
        it.each(
          ACTIONS,
        )("publishes held B from %s without recovering displayed A", async (action) => {
          const d = peer(action);
          native = d;
          function GraphWindow() {
            useGraphData(d.client);
            return <WindowNavigation />;
          }
          const mounted = render(<GraphWindow />);
          await advance();
          expect(useGraphStore.getState().view).toEqual(view("A", action));
          expect(useGraphStore.getState().status).toBe("ready");
          expect(
            d.calls("hylla_graph_window").map((call) => call.query),
          ).toEqual([query("first")]);
          expect(d.calls("hylla_graph_view_register")).toHaveLength(1);
          expect(d.calls("hylla_graph_head")).toEqual([{ scope: SCOPE }]);
          expect(d.settled).toBe(1);

          if (action === "Go to ID") {
            fireEvent.change(screen.getByLabelText("Exact node ID"), {
              target: { value: ID },
            });
          }
          fireEvent.click(
            screen.getByRole("button", { name: action, exact: true }),
          );
          await advance();
          expect(d.pending).toBe(1);
          expect(d.settled).toBe(1);
          expect(
            d.calls("hylla_graph_window").map((call) => call.query),
          ).toEqual([query("first"), target(action)]);
          expect(d.calls("hylla_graph_view_register")).toHaveLength(2);
          const ids = d
            .calls("hylla_graph_view_register")
            .map((call) => call.requestId);
          expect(new Set(ids).size).toBe(2);
          expect(
            d.calls("hylla_graph_window").map((call) => call.requestId),
          ).toEqual(ids);
          expect(useGraphStore.getState().status).toBe("loading");
          expect(useGraphStore.getState().view).toEqual(view("A", action));

          if (withPoll) await advance(POLL_INTERVAL_MS);
          const headsBeforeRelease = withPoll ? 2 : 1;
          expect(d.calls("hylla_graph_head")).toHaveLength(headsBeforeRelease);
          expect(d.headsSettled).toBe(headsBeforeRelease);
          expect(d.pending).toBe(1);
          // Soft assertions keep the release and liveness checks reached on the intended red.
          expect
            .soft(d.calls("hylla_graph_window").map((call) => call.query))
            .toEqual([query("first"), target(action)]);
          expect.soft(d.calls("hylla_graph_view_register")).toHaveLength(2);
          expect.soft(d.settled).toBe(1);
          expect.soft(d.unexpected).toEqual([]);
          expect.soft(d.calls("hylla_graph_view_cancel")).toEqual([]);

          await act(async () => {
            d.release();
            await vi.advanceTimersByTimeAsync(0);
          });
          expect(d.pending).toBe(0);
          expect.soft(useGraphStore.getState().view).toEqual(view("B", action));
          expect.soft(useGraphStore.getState().status).toBe("ready");
          expect.soft(useGraphStore.getState().error).toBeNull();
          expect.soft(useGraphStore.getState().revisionInvalid).toBe(false);
          expect.soft(useGraphStore.getState().scope).toEqual(SCOPE);
          expect.soft(useGraphStore.getState().head).toEqual(HEAD);

          for (let tick = 1; tick <= 2; tick += 1) {
            await advance(POLL_INTERVAL_MS);
            expect(d.calls("hylla_graph_head")).toHaveLength(
              headsBeforeRelease + tick,
            );
            expect(d.headsSettled).toBe(headsBeforeRelease + tick);
            expect
              .soft(useGraphStore.getState().view)
              .toEqual(view("B", action));
            expect.soft(useGraphStore.getState().status).toBe("ready");
          }
          expect
            .soft(d.calls("hylla_graph_window").map((call) => call.query))
            .toEqual([query("first"), target(action)]);
          expect
            .soft(d.calls("hylla_graph_view_register"))
            .toEqual(ids.map((requestId) => ({ requestId })));
          expect.soft(d.calls("hylla_graph_reads_settings")).toHaveLength(2);
          expect.soft(d.settled).toBe(2);
          expect.soft(d.calls("hylla_graph_view_cancel")).toEqual([]);
          mounted.unmount();
          await advance();
          expect.soft(d.calls("hylla_graph_view_cancel")).toEqual([]);
          expect(vi.getTimerCount()).toBe(0);
          await advance(POLL_INTERVAL_MS);
          expect(d.calls("hylla_graph_head")).toHaveLength(
            headsBeforeRelease + 2,
          );
        });
      },
    );
  }
});
