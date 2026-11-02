// @vitest-environment jsdom

import {
  type ArtifactRef,
  createHyllaClient,
  type GraphHead,
  type GraphView,
  type Scope,
} from "@/lib/hylla";
import { HTTP_TIMEOUT_MS } from "@/lib/hylla/transport";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { graphRequestOwner, publishGraphView } from "./graphRequestOwner";
import { useGraphStore } from "./store";
import { useArtifacts } from "./useArtifacts";
import { POLL_INTERVAL_MS, useGraphData } from "./useGraphData";

const A: ArtifactRef = { artifact_id: "ownership-a", branch: "main" };
const B: ArtifactRef = { artifact_id: "ownership-b", branch: "main" };
const scope = (ref: ArtifactRef): Scope => ({ Artifact: ref });
const HEAD_A: GraphHead = { node_count: 1, edge_count: 0, max_snapshot: 1 };
const HEAD_B: GraphHead = { node_count: 1, edge_count: 0, max_snapshot: 7 };

function view(ref: ArtifactRef): GraphView {
  return {
    nodes: [
      {
        id: `${ref.artifact_id}@${ref.branch}/function`,
        name: ref.artifact_id,
        kind: "code.function_item",
        has_children: false,
        enriched: false,
      },
    ],
    edges: [],
    navigation: {
      counts: {
        raw_nodes: 1,
        included_nodes: 1,
        excluded_by_kind: {},
        drawn_edges: 0,
        crossing_edges: 0,
        filtered_edges: 0,
        unresolved_edges: 0,
      },
      window: `window:${ref.artifact_id}`,
      next: null,
      edge_next: null,
      edge_class: "drawn",
      window_size: "whole_corpus",
    },
    node_total: 1,
    edge_total: 0,
    truncated: false,
    concept_groups: [],
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
    },
  };
}

// Keep wire construction independent of the client's decoder and store oracle.
function compactFixture(view: GraphView) {
  return {
    ids: view.nodes.map((node) => node.id),
    relations: [],
    nodes: view.nodes.map((node, index) => [
      index,
      node.name,
      node.kind,
      node.has_children,
      node.enriched,
    ]),
    edges: [],
    node_total: view.node_total,
    edge_total: view.edge_total,
    truncated: view.truncated,
    concept_groups: view.concept_groups,
    excluded: view.excluded,
  };
}

const VIEW_A = view(A);
const VIEW_B = view(B);
const { navigation: _navigationA, ...LEGACY_VIEW_A } = VIEW_A;
type Phase = "head" | "view";
type NativeCall = {
  phase: Phase;
  scope: Scope;
  settled: boolean;
  requestId?: unknown;
};
type Held = {
  phase: Phase | "register" | "cancel";
  finish: (reject?: boolean) => void;
};

// Only the external IPC peer is replaced. Both hooks share the real client,
// deadline transport, and store, as they do in the graph window.
function nativePeer() {
  const calls: NativeCall[] = [];
  const pending = new Set<Held>();
  const unexpected: string[] = [];
  // Proposed IPC contract, not a shipped command: cancel one opaque invocation
  // id, never every request for a scope. Replies remain releasable to test races.
  const cancellations: unknown[] = [];
  const registrations: { requestId: unknown; settled: boolean }[] = [];
  let policy: unknown = {
    registration_lease_ms: 30000,
    registration_max_inflight: 2,
  };
  let holdNextRegistration = false;
  let holdNextCancellation = false;
  let held: { phase: Phase; ref: ArtifactRef; once: boolean } | null = null;
  const heads = new Map<string, GraphHead>();
  const views = new Map<string, GraphView>();
  let failingHead: ArtifactRef | null = null;
  mockIPC(async (command, payload) => {
    if (command === "hylla_list_artifacts") {
      expect(payload).toEqual({});
      return [A, B].map((artifact) => ({
        artifact,
        meta: { display_name: artifact.artifact_id, latest_version: 1 },
      }));
    }
    if (command === "hylla_graph_reads_settings") {
      return policy;
    }
    if (command === "hylla_graph_view_register") {
      const { requestId } = payload as { requestId?: unknown };
      const registration = { requestId, settled: false };
      registrations.push(registration);
      try {
        if (holdNextRegistration) {
          holdNextRegistration = false;
          await new Promise<void>((resolve, reject) => {
            const entry: Held = {
              phase: "register",
              finish(fail = false) {
                pending.delete(entry);
                if (fail) reject(new Error("native registration failure"));
                else resolve();
              },
            };
            pending.add(entry);
          });
        }
        return null;
      } finally {
        registration.settled = true;
      }
    }
    if (command === "hylla_graph_view_cancel") {
      cancellations.push(payload);
      if (holdNextCancellation) {
        holdNextCancellation = false;
        await new Promise<void>((resolve, reject) => {
          const entry: Held = {
            phase: "cancel",
            finish(fail = false) {
              pending.delete(entry);
              const { requestId } = payload as { requestId: string };
              if (fail) reject(`Unknown graph request id: ${requestId}`);
              else resolve();
            },
          };
          pending.add(entry);
        });
      }
      return null;
    }
    const args = payload as {
      requestId?: unknown;
      scope?: Scope;
      query?: {
        scope: Scope;
        kinds: string[];
        include_concept_groups: boolean;
        position?: unknown;
      };
    };
    const phase =
      command === "hylla_graph_head"
        ? "head"
        : command === "hylla_graph_window" ||
            command === "hylla_graph_view_compact"
          ? "view"
          : null;
    if (phase === null) {
      unexpected.push(command);
      throw new Error(`Unexpected IPC command: ${command}`);
    }
    const requestedScope = phase === "head" ? args.scope : args.query?.scope;
    expect([scope(A), scope(B)]).toContainEqual(requestedScope);
    if (phase === "view") {
      expect(args.query).toEqual(
        command === "hylla_graph_window"
          ? {
              scope: requestedScope,
              kinds: [],
              position: args.query?.position,
              edge_after: null,
              edge_class: "drawn",
            }
          : {
              scope: requestedScope,
              kinds: [],
              include_concept_groups: true,
            },
      );
    }
    const call: NativeCall = {
      phase,
      scope: requestedScope as Scope,
      settled: false,
      requestId: args.requestId,
    };
    calls.push(call);
    const isA = JSON.stringify(requestedScope) === JSON.stringify(scope(A));
    const head =
      heads.get(JSON.stringify(requestedScope)) ?? (isA ? HEAD_A : HEAD_B);
    const selected =
      views.get(JSON.stringify(requestedScope)) ?? (isA ? VIEW_A : VIEW_B);
    try {
      if (
        phase === "head" &&
        failingHead &&
        JSON.stringify(requestedScope) === JSON.stringify(scope(failingHead))
      ) {
        throw new Error("picker head native failure");
      }
      if (
        held &&
        phase === held.phase &&
        JSON.stringify(requestedScope) === JSON.stringify(scope(held.ref))
      ) {
        if (held.once) held = null;
        await new Promise<void>((resolve, reject) => {
          const entry: Held = {
            phase,
            finish(fail = false) {
              pending.delete(entry);
              if (fail) reject(new Error("late A native failure"));
              else resolve();
            },
          };
          pending.add(entry);
        });
      }
      if (phase === "head") return head;
      return command === "hylla_graph_window"
        ? { graph: compactFixture(selected), navigation: selected.navigation }
        : compactFixture(selected);
    } finally {
      call.settled = true;
    }
  });
  return {
    calls,
    cancellations,
    registrations,
    setPolicy(next: unknown) {
      policy = next;
    },
    holdRegistration() {
      holdNextRegistration = true;
    },
    holdCancellation() {
      holdNextCancellation = true;
    },
    releasePhase(phase: Phase | "register" | "cancel", fail = false) {
      if (phase !== "cancel") held = null;
      for (const entry of [...pending]) {
        if (entry.phase === phase) entry.finish(fail);
      }
    },
    unexpected,
    hold(phase: Phase, ref = A, once = false) {
      held = { phase, ref, once };
    },
    setView(ref: ArtifactRef, next: GraphView) {
      views.set(JSON.stringify(scope(ref)), next);
    },
    setHead(ref: ArtifactRef, head: GraphHead) {
      heads.set(JSON.stringify(scope(ref)), head);
    },
    failHead(ref: ArtifactRef) {
      failingHead = ref;
    },
    release(fail = false) {
      held = null;
      for (const entry of [...pending]) entry.finish(fail);
    },
    count(phase: Phase, ref: ArtifactRef) {
      return calls.filter(
        (call) =>
          call.phase === phase &&
          JSON.stringify(call.scope) === JSON.stringify(scope(ref)),
      ).length;
    },
    get unresolvedViews() {
      return calls.filter((call) => call.phase === "view" && !call.settled)
        .length;
    },
  };
}

let peer: ReturnType<typeof nativePeer>;
let savedStore: ReturnType<typeof useGraphStore.getState>;
let savedUrl: string;
let savedHistory: unknown;

async function advance(ms = 0) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

function mount(withPoller: boolean, windowed = true) {
  const native = createHyllaClient({ transport: { kind: "tauri" } });
  if (!windowed) native.graphWindowRequest = undefined;
  const client = native;
  return renderHook(
    withPoller
      ? function useGraphWindow() {
          useGraphData(client);
          return useArtifacts(client);
        }
      : function usePicker() {
          return useArtifacts(client);
        },
  );
}

async function select(hook: ReturnType<typeof mount>, ref: ArtifactRef) {
  await act(async () => {
    await hook.result.current.selectArtifact(ref);
  });
}

function expectB() {
  const state = useGraphStore.getState();
  expect.soft(state.scope).toEqual(scope(B));
  expect.soft(state.head).toEqual(HEAD_B);
  expect.soft(state.view).toEqual(VIEW_B);
  expect.soft(state.status).toBe("ready");
  expect.soft(state.error).toBeNull();
}

beforeEach(() => {
  savedStore = useGraphStore.getState();
  savedUrl = window.location.href;
  savedHistory = window.history.state;
  useGraphStore.setState(useGraphStore.getInitialState(), true);
  window.history.replaceState(
    null,
    "",
    `/?artifact_id=${A.artifact_id}&branch=main`,
  );
  vi.useFakeTimers();
  vi.setSystemTime(0);
  peer = nativePeer();
});

afterEach(async () => {
  try {
    cleanup();
    await act(async () => {
      peer.release();
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(peer.unexpected).toEqual([]);
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    clearMocks();
    vi.useRealTimers();
    window.history.replaceState(savedHistory, "", savedUrl);
    useGraphStore.setState(savedStore, true);
  }
});

describe("graph request ownership at the native IPC boundary", () => {
  it("publishes a delayed window response after a poll advances the head sequence", async () => {
    const hook = mount(true);
    await advance();
    peer.hold("view", A, true);
    let switched!: Promise<void>;
    act(() => {
      switched = hook.result.current.selectArtifact(A);
    });
    await advance();
    const beforePoll = useGraphStore.getState().headRequestSequence;
    await advance(POLL_INTERVAL_MS);
    expect(useGraphStore.getState().headRequestSequence).toBeGreaterThan(
      beforePoll,
    );
    await act(async () => {
      peer.releasePhase("view");
      await switched;
    });
    expect(useGraphStore.getState()).toMatchObject({
      view: VIEW_A,
      status: "ready",
      error: null,
    });
    expect(useGraphStore.getState().view?.navigation?.window).toBe(
      "window:ownership-a",
    );
  });
  it.each([
    "unmount",
    "scope replacement",
  ] as const)("queues final-owner release until registration acknowledges (%s)", async (release) => {
    peer.holdRegistration();
    const hook = mount(true);
    await advance();
    // Missing registration must fail here, not as an unexpected mock command.
    expect(peer.registrations).toHaveLength(1);
    const registration = peer.registrations[0]!;
    expect(registration.requestId).toEqual(expect.any(String));
    expect(registration.requestId).not.toBe("");
    expect(registration.settled).toBe(false);
    expect(peer.count("view", A)).toBe(0);
    expect(peer.cancellations).toEqual([]);

    if (release === "unmount") hook.unmount();
    else await select(hook, B);
    await advance();
    expect(registration.settled).toBe(false);
    expect(peer.count("view", A)).toBe(0);
    expect(peer.cancellations).toEqual([]);
    if (release === "scope replacement") {
      expectB();
      const registrationB = peer.registrations[1];
      expect(registrationB?.settled).toBe(true);
      expect(registrationB?.requestId).toEqual(expect.any(String));
      expect(registrationB?.requestId).not.toBe(registration.requestId);
      const requestB = peer.calls.find(
        (call) =>
          call.phase === "view" &&
          JSON.stringify(call.scope) === JSON.stringify(scope(B)),
      );
      expect(requestB?.requestId).toBe(registrationB?.requestId);
    }
    const revision = useGraphStore.getState().revision;
    await act(async () => {
      peer.release();
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(registration.settled).toBe(true);
    expect(peer.cancellations).toEqual([{ requestId: registration.requestId }]);
    expect(peer.count("view", A)).toBe(0);
    expect(peer.unresolvedViews).toBe(0);
    expect(useGraphStore.getState().revision).toBe(revision);
    await advance(POLL_INTERVAL_MS);
    expect(peer.cancellations).toEqual([{ requestId: registration.requestId }]);
    expect(peer.count("view", A)).toBe(0);
    if (release === "scope replacement") expectB();
  });

  it("owner release after an unknown ack never starts a late read", async () => {
    peer.holdRegistration();
    const hook = mount(false);
    // The picker alone loads rows; a selection starts its graph request.
    let selecting!: Promise<void>;
    act(() => {
      selecting = hook.result.current.selectArtifact(A);
    });
    await advance();
    expect(peer.registrations).toHaveLength(1);
    await advance(HTTP_TIMEOUT_MS);
    await selecting;
    expect(peer.count("view", A)).toBe(0);
    expect(useGraphStore.getState().status).toBe("error");
    const id = peer.registrations[0]?.requestId;
    hook.unmount();
    await advance();
    expect(peer.cancellations).toEqual([]);
    peer.release();
    await advance();
    expect(peer.cancellations).toEqual([{ requestId: id }]);
    expect(peer.count("view", A)).toBe(0);
  });

  it("an equal query recovers a lost registration acknowledgement after its display error", async () => {
    peer.holdRegistration();
    const api = createHyllaClient({ transport: { kind: "tauri" } });
    const query = { scope: scope(A), kinds: [], include_concept_groups: true };
    const first = api.graphViewCompactRequest!(query);
    const failure = expect(first.display).rejects.toMatchObject({
      kind: "tauri",
      timeoutMs: HTTP_TIMEOUT_MS,
    });
    await advance(HTTP_TIMEOUT_MS);
    await failure;
    expect(peer.count("view", A)).toBe(0);
    const retry = api.graphViewCompactRequest!(query);
    expect(retry.completion).toBe(first.completion);
    await advance();
    await expect(retry.display).resolves.toEqual(LEGACY_VIEW_A);
    expect(peer.registrations).toHaveLength(2);
    expect(peer.registrations[1]?.requestId).toBe(
      peer.registrations[0]?.requestId,
    );
    expect(peer.count("view", A)).toBe(1);
    peer.release();
    await advance();
    expect(peer.count("view", A)).toBe(1);
    expect(peer.cancellations).toEqual([]);
  });

  it("bounds unresolved registration callbacks across cancellation and equal-query replacement", async () => {
    const api = createHyllaClient({ transport: { kind: "tauri" } });
    const query = { scope: scope(A), kinds: [], include_concept_groups: true };
    peer.holdRegistration();
    const first = api.graphViewCompactRequest!(query);
    const firstTimeout = expect(first.display).rejects.toMatchObject({
      timeoutMs: HTTP_TIMEOUT_MS,
    });
    await advance(HTTP_TIMEOUT_MS);
    await firstTimeout;
    peer.holdRegistration();
    const retry = api.graphViewCompactRequest!(query);
    const retryTimeout = expect(retry.display).rejects.toMatchObject({
      timeoutMs: HTTP_TIMEOUT_MS,
    });
    await advance(HTTP_TIMEOUT_MS);
    await retryTimeout;
    expect(peer.registrations).toHaveLength(2);
    expect(peer.registrations[0]?.requestId).toBe(
      peer.registrations[1]?.requestId,
    );
    const exhausted = api.graphViewCompactRequest!(query);
    await expect(exhausted.display).rejects.toThrow(
      "Graph registration limit reached (2 unresolved acknowledgements)",
    );
    expect(peer.registrations).toHaveLength(2);

    const cancelled = first.cancel!();
    const firstCompletion = expect(first.completion).rejects.toThrow(
      "Graph view was cancelled",
    );
    const replacement = api.graphViewCompactRequest!(query);
    await expect(replacement.display).rejects.toThrow(
      "Graph registration limit reached",
    );
    await expect(replacement.completion).rejects.toThrow(
      "Graph registration limit reached",
    );
    expect(peer.registrations).toHaveLength(2);
    peer.releasePhase("register");
    await advance();
    await cancelled;
    await firstCompletion;
    expect(peer.count("view", A)).toBe(0);

    // Two settled callbacks release two slots, never the replacement's slot.
    const control = api.graphViewCompactRequest!(query);
    await expect(control.display).resolves.toEqual(LEGACY_VIEW_A);
    expect(peer.registrations).toHaveLength(3);
    expect(peer.count("view", A)).toBe(1);
  });

  it.each([
    null,
    {},
    { registration_lease_ms: 30000, registration_max_inflight: 0 },
  ])("refuses an absent or corrupt graph_reads declaration (%j)", async (policy) => {
    peer.setPolicy(policy);
    mount(true);
    await advance();
    expect(useGraphStore.getState()).toMatchObject({
      status: "error",
      error: expect.stringContaining("Invalid graph_reads registration policy"),
    });
    expect(peer.registrations).toHaveLength(0);
    expect(peer.count("view", A)).toBe(0);
  });

  it("surfaces the declared registration limit without stopping head polling", async () => {
    peer.setPolicy({
      registration_lease_ms: 30000,
      registration_max_inflight: 1,
    });
    peer.holdRegistration();
    mount(true);
    await advance();
    await advance(HTTP_TIMEOUT_MS);
    await advance(POLL_INTERVAL_MS);
    expect(useGraphStore.getState()).toMatchObject({
      status: "error",
      error: expect.stringContaining("Graph registration limit reached"),
    });
    const heads = peer.count("head", A);
    await advance(POLL_INTERVAL_MS);
    expect(peer.count("head", A)).toBe(heads + 1);
    expect(peer.registrations).toHaveLength(1);
    peer.releasePhase("register");
    await advance();
    await advance(POLL_INTERVAL_MS);
    expect(useGraphStore.getState().status).toBe("ready");
    expect(peer.count("view", A)).toBe(1);
  });

  it("does not renew the original registration lease when retrying a lost acknowledgement", async () => {
    const api = createHyllaClient({ transport: { kind: "tauri" } });
    const query = { scope: scope(A), kinds: [], include_concept_groups: true };
    peer.holdRegistration();
    const first = api.graphViewCompactRequest!(query);
    const timeout = expect(first.display).rejects.toMatchObject({
      timeoutMs: HTTP_TIMEOUT_MS,
    });
    await advance(HTTP_TIMEOUT_MS);
    await timeout;
    await advance(20000);
    const retry = api.graphViewCompactRequest!(query);
    await expect(retry.display).rejects.toThrow(
      "Graph registration lease expired",
    );
    expect(peer.registrations).toHaveLength(1);
    const cancelled = first.cancel!();
    const completion = expect(first.completion).rejects.toThrow(
      "Graph view was cancelled",
    );
    peer.releasePhase("register");
    await advance();
    await cancelled;
    await completion;
    expect(peer.count("view", A)).toBe(0);
  });

  it("explicitly cancels only the pending native view on scope replacement", async () => {
    peer.hold("view");
    const hook = mount(true);
    await advance();
    expect(peer.unresolvedViews).toBe(1);
    const requestA = peer.calls.find((call) => call.phase === "view");
    expect(requestA).toBeDefined();
    expect(peer.cancellations).toEqual([]);

    await select(hook, B);
    expectB();
    // Assert the missing effect first, not the proposed id's presence at setup.
    expect(peer.cancellations).toHaveLength(1);
    expect(requestA?.requestId).toEqual(expect.any(String));
    expect(requestA?.requestId).not.toBe("");
    expect(peer.cancellations).toEqual([{ requestId: requestA?.requestId }]);
    const requestB = peer.calls.find(
      (call) =>
        call.phase === "view" &&
        JSON.stringify(call.scope) === JSON.stringify(scope(B)),
    );
    expect(requestB?.requestId).toEqual(expect.any(String));
    expect(requestB?.requestId).not.toBe(requestA?.requestId);
    await act(async () => {
      peer.release();
    });
    expectB();
    expect(peer.cancellations).toHaveLength(1);
  });

  it("a delayed unknown-id cancellation failure for completed A cannot replace ready B", async () => {
    peer.hold("view");
    peer.holdCancellation();
    const hook = mount(true);
    await advance();
    expect(peer.unresolvedViews).toBe(1);
    const requestA = peer.calls.find((call) => call.phase === "view");
    expect(requestA?.requestId).toEqual(expect.any(String));

    await select(hook, B);
    expectB();
    expect(peer.cancellations).toEqual([{ requestId: requestA?.requestId }]);
    // Native completion removes A's registry entry before cancel reaches it.
    await act(async () => {
      peer.releasePhase("view");
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(requestA?.settled).toBe(true);
    expect(peer.unresolvedViews).toBe(0);
    expectB();
    const ready = useGraphStore.getState();
    const diagnostic = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      await act(async () => {
        peer.releasePhase("cancel", true);
        await vi.advanceTimersByTimeAsync(0);
      });
      expectB();
      expect(useGraphStore.getState()).toBe(ready);
      expect(diagnostic).toHaveBeenCalledExactlyOnceWith(
        `Graph cancellation failed: Unknown graph request id: ${requestA?.requestId}`,
      );
    } finally {
      diagnostic.mockRestore();
    }
  });

  it("explicitly cancels the pending native view on last viewer unmount", async () => {
    peer.hold("view");
    const hook = mount(true);
    await advance();
    expect(peer.unresolvedViews).toBe(1);
    const request = peer.calls.find((call) => call.phase === "view");
    expect(peer.cancellations).toEqual([]);
    hook.unmount();
    await advance();
    expect(peer.cancellations).toHaveLength(1);
    expect(request?.requestId).toEqual(expect.any(String));
    expect(request?.requestId).not.toBe("");
    expect(peer.cancellations).toEqual([{ requestId: request?.requestId }]);
    const revision = useGraphStore.getState().revision;
    await act(async () => {
      peer.release();
    });
    expect(useGraphStore.getState().revision).toBe(revision);
    expect(peer.cancellations).toHaveLength(1);
  });

  it("picker-only unmount preserves native work until the surviving viewer unmounts", async () => {
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    const poller = renderHook(() => useGraphData(client));
    const picker = renderHook(() => useArtifacts(client));
    await advance();
    peer.hold("view", B);
    let selectingB!: Promise<void>;
    act(() => {
      selectingB = picker.result.current.selectArtifact(B);
    });
    await advance();
    expect(peer.unresolvedViews).toBe(1);
    const request = peer.calls.find(
      (call) =>
        call.phase === "view" &&
        JSON.stringify(call.scope) === JSON.stringify(scope(B)),
    );
    picker.unmount();
    await advance(POLL_INTERVAL_MS);
    expect(peer.cancellations).toEqual([]);
    expect(peer.count("view", B)).toBe(1);
    expect(peer.unresolvedViews).toBe(1);

    poller.unmount();
    await advance();
    expect(peer.cancellations).toHaveLength(1);
    expect(request?.requestId).toEqual(expect.any(String));
    expect(request?.requestId).not.toBe("");
    expect(peer.cancellations).toEqual([{ requestId: request?.requestId }]);
    await act(async () => {
      peer.release();
      await selectingB;
    });
  });

  it("display timeout never cancels and an equal retry joins actual native completion", async () => {
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    peer.hold("view");
    renderHook(() => useGraphData(client));
    await advance();
    const query = {
      scope: scope(A),
      kinds: [],
      position: "first" as const,
      edge_after: null,
      edge_class: "drawn" as const,
    };
    const original = client.graphWindowRequest!(query);
    let completed = false;
    void original.completion.then(() => {
      completed = true;
    });
    await advance(HTTP_TIMEOUT_MS);
    expect(useGraphStore.getState()).toMatchObject({
      status: "error",
      error: expect.stringContaining("timed out"),
      view: null,
    });
    await advance(POLL_INTERVAL_MS);
    const retry = client.graphWindowRequest!(query);
    expect(retry.completion).toBe(original.completion);
    expect(peer.count("view", A)).toBe(1);
    expect(peer.unresolvedViews).toBe(1);
    expect(completed).toBe(false);
    expect(peer.cancellations).toEqual([]);
    await act(async () => {
      peer.release();
      await expect(retry.completion).resolves.toEqual(VIEW_A);
    });
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(A),
      head: HEAD_A,
      view: VIEW_A,
      status: "ready",
      error: null,
    });
    await advance(POLL_INTERVAL_MS);
    expect(completed).toBe(true);
    expect(peer.unresolvedViews).toBe(0);
    expect(peer.count("view", A)).toBe(1);
    expect(peer.cancellations).toEqual([]);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(A),
      view: VIEW_A,
      status: "ready",
      error: null,
    });
  });

  it("keeps a changed head's pinned window until an explicit restart", async () => {
    const hook = mount(true);
    await advance();
    expect(peer.count("head", A)).toBe(1);
    expect(peer.count("view", A)).toBe(1);
    expect(peer.unresolvedViews).toBe(0);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(A),
      head: HEAD_A,
      view: VIEW_A,
      status: "ready",
      error: null,
    });

    const newerHead: GraphHead = {
      ...HEAD_A,
      max_snapshot: HEAD_A.max_snapshot + 1,
    };
    const newerView: GraphView = {
      ...VIEW_A,
      navigation: { ...VIEW_A.navigation!, window: "window:ownership-a-new" },
      nodes: [
        ...VIEW_A.nodes,
        {
          id: `${A.artifact_id}@${A.branch}/second-function`,
          name: "second-function",
          kind: "code.function_item",
          has_children: false,
          enriched: false,
        },
      ],
      node_total: VIEW_A.node_total + 1,
    };
    peer.setHead(A, newerHead);
    peer.setView(A, newerView);
    await advance(POLL_INTERVAL_MS);
    expect(peer.count("head", A)).toBe(2);
    expect(peer.count("view", A)).toBe(1);
    expect(useGraphStore.getState()).toMatchObject({
      view: VIEW_A,
      head: newerHead,
      revisionInvalid: true,
      status: "error",
      error:
        "The graph changed. Restart the graph window to read the new revision.",
    });
    await advance(POLL_INTERVAL_MS);
    expect(peer.count("view", A)).toBe(1);
    expect(useGraphStore.getState().revisionInvalid).toBe(true);
    await select(hook, A);
    expect(peer.count("view", A)).toBe(2);
    expect(peer.unresolvedViews).toBe(0);
    expect(peer.cancellations).toEqual([]);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(A),
      head: newerHead,
      view: newerView,
      status: "ready",
      error: null,
    });

    await advance(POLL_INTERVAL_MS);
    expect(peer.count("head", A)).toBe(5);
    expect(peer.count("view", A)).toBe(2);
    expect(useGraphStore.getState().revisionInvalid).toBe(false);
  });

  it("a delayed old-revision navigation cannot erase the polled restart alert", async () => {
    mount(true);
    await advance();
    const api = createHyllaClient({ transport: { kind: "tauri" } });
    const oldPage = {
      ...VIEW_A,
      navigation: { ...VIEW_A.navigation!, window: "old-page" },
    };
    peer.setView(A, oldPage);
    peer.hold("view", A, true);
    const owner = graphRequestOwner();
    let navigating!: Promise<void>;
    act(() => {
      navigating = publishGraphView(
        api,
        scope(A),
        owner,
        Promise.resolve(true),
        { next: "old-next" },
      );
    });
    await advance();
    expect(peer.unresolvedViews).toBe(1);
    // Let the poller adopt navigation ownership before the mutation.
    await advance(POLL_INTERVAL_MS);
    peer.setHead(A, { ...HEAD_A, max_snapshot: 2 });
    peer.setView(A, {
      ...VIEW_A,
      navigation: { ...VIEW_A.navigation!, window: "new-revision" },
    });
    await advance(POLL_INTERVAL_MS);
    const pinned = useGraphStore.getState();
    expect(pinned).toMatchObject({
      view: VIEW_A,
      status: "error",
      revisionInvalid: true,
      error:
        "The graph changed. Restart the graph window to read the new revision.",
    });
    await act(async () => {
      peer.releasePhase("view");
      await navigating;
    });
    expect(peer.unresolvedViews).toBe(0);
    expect(useGraphStore.getState()).toBe(pinned);
    await advance(POLL_INTERVAL_MS * 2);
    expect(useGraphStore.getState()).toMatchObject({
      view: VIEW_A,
      status: "error",
      revisionInvalid: true,
      error: pinned.error,
    });
  });

  it("still refreshes the legacy compact view when its head changes", async () => {
    mount(true, false);
    await advance();
    expect(useGraphStore.getState().view).toEqual(LEGACY_VIEW_A);
    const next = {
      ...VIEW_A,
      nodes: [{ ...VIEW_A.nodes[0]!, name: "changed" }],
    };
    peer.setHead(A, { ...HEAD_A, max_snapshot: 2 });
    peer.setView(A, next);
    await advance(POLL_INTERVAL_MS);
    const { navigation: _navigation, ...legacyNext } = next;
    expect(peer.count("view", A)).toBe(2);
    expect(useGraphStore.getState()).toMatchObject({
      view: legacyNext,
      status: "ready",
      error: null,
    });
  });

  it("a late picker view success cannot erase its head failure", async () => {
    const hook = mount(false);
    await advance();
    expect(hook.result.current.rows.map((row) => row.ref)).toEqual([A, B]);
    await select(hook, A);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(A),
      head: HEAD_A,
      view: VIEW_A,
      status: "ready",
      error: null,
    });

    peer.hold("view", B);
    peer.failHead(B);
    let selectingB!: Promise<void>;
    act(() => {
      selectingB = hook.result.current.selectArtifact(B);
    });
    await advance();
    expect(peer.count("head", B)).toBe(1);
    expect(peer.count("view", B)).toBe(1);
    expect(peer.unresolvedViews).toBe(1);
    const headError = useGraphStore.getState().error;
    expect(headError).toEqual(expect.any(String));
    expect(headError?.length).toBeGreaterThan(0);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(B),
      status: "error",
      error: headError,
    });

    await act(async () => {
      peer.release();
      await selectingB;
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(peer.unresolvedViews).toBe(0);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(B),
      view: VIEW_B,
      status: "error",
      error: headError,
    });
  });

  it("an old picker head cannot replace a newer polled head for B", async () => {
    const hook = mount(true);
    await advance();
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(A),
      head: HEAD_A,
      view: VIEW_A,
      status: "ready",
      error: null,
    });
    peer.hold("head", B, true);
    let selectingB!: Promise<void>;
    act(() => {
      selectingB = hook.result.current.selectArtifact(B);
    });
    await advance();
    expect(peer.count("head", B)).toBe(1);
    expect(
      peer.calls.filter((call) => call.phase === "head" && !call.settled),
    ).toHaveLength(1);
    expect(useGraphStore.getState()).toMatchObject({
      view: VIEW_B,
      status: "loading",
      revisionInvalid: false,
      error: null,
    });

    const newerHead: GraphHead = {
      ...HEAD_B,
      max_snapshot: HEAD_B.max_snapshot + 1,
    };
    peer.setHead(B, newerHead);
    await advance(POLL_INTERVAL_MS);
    expect(peer.count("head", B)).toBe(2);
    expect(peer.count("view", B)).toBe(2);
    expect(peer.unresolvedViews).toBe(0);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(B),
      head: newerHead,
      view: VIEW_B,
      status: "ready",
      error: null,
    });
    await act(async () => {
      peer.release();
      await selectingB;
    });
    expect(peer.calls.every((call) => call.settled)).toBe(true);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(B),
      head: newerHead,
      view: VIEW_B,
      status: "ready",
      error: null,
    });
  });

  it("a surviving poller recovers B after only the picker unmounts with an equal-marker view pending", async () => {
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    renderHook(() => useGraphData(client));
    const picker = renderHook(() => useArtifacts(client));
    await advance();
    expect(picker.result.current.rows.map((row) => row.ref)).toEqual([A, B]);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(A),
      head: HEAD_A,
      view: VIEW_A,
      status: "ready",
      error: null,
    });
    peer.setHead(B, { ...HEAD_A });
    peer.hold("view", B);
    let selectingB!: Promise<void>;
    act(() => {
      selectingB = picker.result.current.selectArtifact(B);
    });
    await advance();
    expect(peer.count("head", B)).toBe(1);
    expect(peer.count("view", B)).toBe(1);
    expect(peer.unresolvedViews).toBe(1);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(B),
      head: HEAD_A,
      status: "loading",
    });
    picker.unmount();
    await act(async () => {
      peer.release();
      await selectingB;
    });
    expect(peer.unresolvedViews).toBe(0);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(B),
      head: HEAD_A,
      view: null,
      status: "loading",
    });
    const headsBeforePoll = peer.count("head", B);
    await advance(POLL_INTERVAL_MS);
    expect(peer.count("head", B)).toBe(headsBeforePoll + 1);
    expect(peer.count("head", A)).toBe(1);
    expect(peer.count("view", B)).toBe(2);
    expect(peer.unresolvedViews).toBe(0);
    expect(peer.cancellations).toEqual([]);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(B),
      head: HEAD_A,
      view: VIEW_B,
      status: "ready",
      error: null,
    });
  });

  it.each([
    "resolve",
    "reject",
  ] as const)("a superseded picker request cannot publish after B (%s A)", async (outcome) => {
    const hook = mount(false);
    await advance();
    expect(hook.result.current.rows.map((row) => row.ref)).toEqual([A, B]);
    peer.hold("view");
    let selectingA!: Promise<void>;
    act(() => {
      selectingA = hook.result.current.selectArtifact(A);
    });
    await advance();
    expect(peer.count("view", A)).toBe(1);
    expect(peer.unresolvedViews).toBe(1);
    await select(hook, B);
    expectB();
    const revision = useGraphStore.getState().revision;
    await act(async () => {
      peer.release(outcome === "reject");
      await selectingA;
    });
    expect(peer.count("view", B)).toBe(1);
    expectB();
    expect(useGraphStore.getState().revision).toBe(revision);
  });

  it.each([
    ["head", "resolve"],
    ["head", "reject"],
    ["view", "resolve"],
    ["view", "reject"],
  ] as const)("bootstrap A cannot publish after B (held %s, %s)", async (phase, outcome) => {
    peer.hold(phase);
    const hook = mount(true);
    await advance();
    expect(peer.count(phase, A)).toBe(1);
    expect(peer.count("view", A)).toBe(phase === "view" ? 1 : 0);
    await select(hook, B);
    expectB();
    const revision = useGraphStore.getState().revision;
    await act(async () => {
      peer.release(outcome === "reject");
      await vi.advanceTimersByTimeAsync(0);
    });
    expectB();
    expect(useGraphStore.getState().revision).toBe(revision);
  });

  it("polls B, not the bootstrap artifact, after the picker selects B", async () => {
    const hook = mount(true);
    await advance();
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(A),
      head: HEAD_A,
      view: VIEW_A,
      status: "ready",
      error: null,
    });
    expect(peer.count("head", A)).toBe(1);
    expect(peer.count("view", A)).toBe(1);
    await select(hook, B);
    expectB();
    const before = peer.calls.length;
    await advance(POLL_INTERVAL_MS * 2);
    const polls = peer.calls
      .slice(before)
      .filter((call) => call.phase === "head");
    expect(polls.map((call) => call.scope)).toEqual([scope(B), scope(B)]);
    expect(peer.count("head", A)).toBe(1);
    expectB();
  });

  it("retries heads after the display deadline, shares the pending native view, and recovers by the next poll after release", async () => {
    peer.hold("view");
    mount(true);
    await advance();
    expect(peer.count("head", A)).toBe(1);
    expect(peer.count("view", A)).toBe(1);
    expect(peer.unresolvedViews).toBe(1);
    await advance(HTTP_TIMEOUT_MS - 1);
    expect(useGraphStore.getState().status).toBe("loading");
    expect(peer.count("view", A)).toBe(1);
    await advance(1);
    expect(useGraphStore.getState()).toMatchObject({
      status: "error",
      error: expect.stringContaining("timed out"),
      view: null,
    });
    // The deadline must free head polling without duplicating native work.
    // Capture after the deadline: its timestamp can also contain a poll tick.
    const headsAtDeadline = peer.count("head", A);
    for (let retry = 1; retry <= 3; retry += 1) {
      await advance(POLL_INTERVAL_MS);
      expect.soft(peer.count("head", A)).toBe(headsAtDeadline + retry);
      expect.soft(peer.count("view", A)).toBe(1);
      expect.soft(peer.unresolvedViews).toBe(1);
    }
    expect(useGraphStore.getState().view).toBeNull();

    // Recovery is due while mounted, at latest on the next poll. A late
    // result may satisfy the retry, or the next poll may read the settled view.
    await act(async () => {
      peer.release();
      await vi.advanceTimersByTimeAsync(0);
    });
    const headsAtRelease = peer.count("head", A);
    await advance(POLL_INTERVAL_MS);
    expect(peer.count("head", A)).toBe(headsAtRelease + 1);
    expect(peer.unresolvedViews).toBe(0);
    expect(useGraphStore.getState()).toMatchObject({
      scope: scope(A),
      head: HEAD_A,
      view: VIEW_A,
      status: "ready",
      error: null,
    });
  });
});
